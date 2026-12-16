use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bullet_core::phase::GamePhase;
use bullet_core::state::{StateSender, clear_for_new_game, set_lcu_connected, set_phase};
use bullet_platform::watch::FolderWatch;
use futures_util::{SinkExt, StreamExt};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, warn};

use super::request_log::elapsed_ms;
use super::tls::make_lcu_tls_connector;
use crate::client::{DEFAULT_LCU_TIMEOUT, LcuClient};
use crate::error::LcuError;
use crate::lockfile::{Lockfile, seen_lockfile_dir};
use crate::websocket::{
    BackoffManager, LcuEvent, TOPIC_CHAMP_SELECT, TOPIC_GAMEFLOW, TOPIC_LOBBY,
    dispatch_event_to_state, make_subscribe_frame, rearm_unreadable_warnings,
};

mod sync;
mod watch;

macro_rules! quiet_when {
    ($quiet:expr, $($rest:tt)*) => {
        if $quiet { tracing::debug!($($rest)*) } else { tracing::info!($($rest)*) }
    };
}
const IDLE_REPORT_INTERVAL: Duration = Duration::from_secs(300);

const STABLE_SESSION: Duration = Duration::from_secs(10);
const CLIENT_WATCH_MAX_WAIT: Duration = Duration::from_secs(15);
const FOLDER_CHANGE_THROTTLE: Duration = Duration::from_secs(1);

#[derive(Debug, Default)]
struct ConnectStreak {
    failures: u32,
}

impl ConnectStreak {
    fn failed(&mut self) -> bool {
        self.failures = self.failures.saturating_add(1);
        self.failures == 1
    }

    fn connected(&mut self) {
        self.failures = 0;
    }
}

pub struct LcuObserver {
    explicit_lockfile: Option<PathBuf>,
    state_tx: StateSender,
}

impl LcuObserver {
    pub fn new(state_tx: StateSender, explicit_lockfile: Option<PathBuf>) -> Self {
        Self {
            explicit_lockfile,
            state_tx,
        }
    }

    pub async fn run(&self, token: CancellationToken) {
        let mut backoff = BackoffManager::for_lcu_reconnect();
        let folder_watch = Arc::new(FolderWatch::new());
        let mut seen_dir: Option<PathBuf> = None;

        let mut waiting_since: Option<Instant> = None;
        let mut last_idle_report = Instant::now();
        let mut attempts: u32 = 0;
        let mut streak = ConnectStreak::default();

        while !token.is_cancelled() {
            attempts = attempts.saturating_add(1);
            let discover_started = Instant::now();
            let explicit = self.explicit_lockfile.clone();
            let seen_for_discover = seen_dir.clone();
            let discovery = tokio::task::spawn_blocking(move || {
                Lockfile::discover_with_seen(explicit.as_deref(), seen_for_discover.as_deref())
                    .map_err(|e| e.to_string())
            });

            let lock_res = tokio::select! {
                () = token.cancelled() => {
                    folder_watch.wake();
                    info!("LCU observer cancelled during lockfile discovery");
                    break;
                }
                joined = discovery => match joined {
                    Ok(res) => res,
                    Err(e) => {
                        warn!(
                            elapsed_ms = elapsed_ms(discover_started),
                            error = %e,
                            "Lockfile discovery task failed to join"
                        );
                        Err(LcuError::LockfileNotFound.to_string())
                    }
                },
            };

            if let Some(updated_seen) = seen_lockfile_dir() {
                seen_dir = Some(updated_seen);
            }

            let (had_lockfile, session) = match lock_res {
                Ok(lockfile) => {
                    let retrying = streak.failures > 0;
                    quiet_when!(
                        retrying,
                        pid = lockfile.pid,
                        port = lockfile.port,
                        attempt = attempts,
                        discover_ms = elapsed_ms(discover_started),
                        source = %lockfile.process_name,
                        "League Client lockfile detected. Initiating connection."
                    );

                    let outcome = self
                        .handle_connected_session(&lockfile, &token, attempts, streak.failures)
                        .await;

                    let previous_phase = self.state_tx.borrow().phase;
                    quiet_when!(
                        retrying && outcome.is_err(),
                        previous_phase = ?previous_phase,
                        "LCU session closed; match state reset"
                    );
                    set_lcu_connected(&self.state_tx, false);
                    clear_for_new_game(&self.state_tx);
                    set_phase(&self.state_tx, GamePhase::None);

                    let lasted = match outcome {
                        Ok(lasted) => {
                            streak.connected();
                            lasted
                        }
                        Err((stage, e)) => {
                            if streak.failed() {
                                warn!(
                                    stage,
                                    attempt = attempts,
                                    pid = lockfile.pid,
                                    port = lockfile.port,
                                    error = %e,
                                    "LCU connect failed; retrying while the client starts"
                                );
                            } else {
                                debug!(
                                    stage,
                                    attempt = attempts,
                                    failed_connects = streak.failures,
                                    error = %e,
                                    "LCU connect failed again"
                                );
                            }
                            None
                        }
                    };
                    (true, lasted)
                }
                Err(_) => (false, None),
            };

            if token.is_cancelled() {
                break;
            }
            if session.is_some_and(|lasted| lasted >= STABLE_SESSION) {
                backoff.reset();
                waiting_since = None;
                attempts = 0;
                continue;
            }

            let reason = match (had_lockfile, session) {
                (false, _) => "no_lockfile",
                (true, Some(_)) => "unstable_session",
                (true, None) => "connect_failed",
            };
            if let Some(since) = waiting_since {
                if last_idle_report.elapsed() >= IDLE_REPORT_INTERVAL {
                    last_idle_report = Instant::now();
                    info!(
                        waited_s = since.elapsed().as_secs(),
                        attempts, reason, "Still waiting for the League Client"
                    );
                }
            } else {
                waiting_since = Some(Instant::now());
                last_idle_report = Instant::now();
                info!(reason, "League Client not connected; waiting for it");
            }

            if !had_lockfile {
                backoff.reset();
                if self
                    .wait_for_client_watch(&folder_watch, seen_dir.as_deref(), &token)
                    .await
                {
                    continue;
                }
                if token.is_cancelled() {
                    break;
                }
            }

            let delay = backoff.next_delay();
            if let Some(lasted) = session {
                warn!(
                    duration_s = lasted.as_secs(),
                    next_delay_ms = delay.as_millis(),
                    "LCU session was unstable; reconnecting after a delay"
                );
            } else {
                debug!(
                    attempt = backoff.attempts(),
                    delay_ms = delay.as_millis(),
                    "LCU reconnect backoff"
                );
            }
            tokio::select! {
                () = tokio::time::sleep(delay) => {}
                () = token.cancelled() => {
                    info!("LCU observer loop cancelled during discovery backoff");
                    break;
                }
            }
        }

        info!("LCU observer task finished cleanly");
    }

    async fn handle_connected_session(
        &self,
        lockfile: &Lockfile,
        token: &CancellationToken,
        attempt: u32,
        failed_connects: u32,
    ) -> Result<Option<Duration>, (&'static str, LcuError)> {
        let connect_started = Instant::now();
        let rest_client =
            LcuClient::new(lockfile, DEFAULT_LCU_TIMEOUT).map_err(|e| ("rest_client", e))?;

        let mut req = lockfile
            .ws_url()
            .into_client_request()
            .map_err(|e| ("ws_request", LcuError::Parse(e.to_string())))?;

        req.headers_mut().insert(
            "Authorization",
            lockfile.basic_auth_header().parse().map_err(
                |e: reqwest::header::InvalidHeaderValue| {
                    ("ws_request", LcuError::Parse(e.to_string()))
                },
            )?,
        );

        let connector = make_lcu_tls_connector();
        let connect =
            tokio_tungstenite::connect_async_tls_with_config(req, None, false, Some(connector));
        let (mut ws_stream, _) = tokio::select! {
            () = token.cancelled() => {
                info!("LCU observer cancelled during WebSocket connect");
                return Ok(None);
            }
            res = connect => res.map_err(|e| ("ws_connect", LcuError::WebSocket(e.to_string())))?,
        };

        info!(
            attempt,
            failed_connects,
            connect_ms = elapsed_ms(connect_started),
            "LCU WebSocket connected"
        );

        let sub_gameflow = make_subscribe_frame(TOPIC_GAMEFLOW);
        let sub_champ_select = make_subscribe_frame(TOPIC_CHAMP_SELECT);
        let sub_lobby = make_subscribe_frame(TOPIC_LOBBY);

        for frame in [sub_gameflow, sub_champ_select, sub_lobby] {
            ws_stream
                .send(Message::Text(frame.into()))
                .await
                .map_err(|e| ("subscribe", LcuError::WebSocket(e.to_string())))?;
        }

        debug!("Subscribed to gameflow, champ-select and lobby LCU event streams");

        let sync_started = Instant::now();
        let phase = tokio::select! {
            () = token.cancelled() => {
                info!("LCU observer cancelled during initial REST sync");
                return Ok(None);
            }
            phase = self.sync_initial_state(&rest_client) => phase,
        };
        set_lcu_connected(&self.state_tx, true);
        rearm_unreadable_warnings();
        info!(
            attempt,
            sync_ms = elapsed_ms(sync_started),
            phase = ?phase,
            summoner_known = self.state_tx.borrow().local_puuid.is_some(),
            "LCU ready"
        );

        let started = Instant::now();
        let mut undecodable_frames = 0u32;
        let mut ignored_frames = 0u32;
        let mut live_sync_failures = 0u32;
        let mut close_code: Option<u16> = None;
        let mut close_reason = String::new();
        let reason = loop {
            tokio::select! {
                () = token.cancelled() => {
                    info!("LCU session received cancellation signal; closing stream");
                    let _ = ws_stream.close(None).await; // ignore-ok: closing a socket we are done with
                    return Ok(None);
                }
                msg_opt = ws_stream.next() => {
                    match msg_opt {
                        Some(Ok(Message::Text(text))) => match LcuEvent::parse(&text) {
                            Ok(Some(event)) => {
                                dispatch_event_to_state(&self.state_tx, &event);
                                let needs_reconnect_champ = {
                                    let s = self.state_tx.borrow();
                                    s.phase == GamePhase::Reconnect && s.champion_id.is_none()
                                };
                                if needs_reconnect_champ
                                    && let Err(e) = self.sync_live_game_selection(&rest_client).await
                                {
                                    live_sync_failures += 1;
                                    if live_sync_failures == 1 {
                                        warn!(error = %e, "Live match champion unavailable during reconnect; retrying on the next client event");
                                    } else {
                                        debug!(error = %e, attempt = live_sync_failures, "Live match champion still unavailable during reconnect");
                                    }
                                }
                            }
                            Ok(None) => {}
                            Err(e) => {
                                undecodable_frames += 1;
                                if undecodable_frames == 1 {
                                    warn!(error = %e, bytes = text.len(), "LCU event frame could not be decoded; the client protocol may have changed");
                                } else {
                                    debug!(error = %e, bytes = text.len(), "LCU event frame could not be decoded");
                                }
                            }
                        },
                        Some(Ok(Message::Ping(payload))) => {
                            let _ = ws_stream.send(Message::Pong(payload)).await; // ignore-ok: a pong that cannot be sent means the socket is gone; the read loop reports it
                        }
                        Some(Ok(Message::Close(frame))) => {
                            if let Some(frame) = frame {
                                close_code = Some(u16::from(frame.code));
                                close_reason = frame.reason.to_string();
                            }
                            break "close frame from the client";
                        }
                        Some(Err(e)) => {
                            warn!(error = %e, "LCU WebSocket read error");
                            break "read error";
                        }
                        None => break "stream ended",
                        _ => ignored_frames += 1,
                    }
                }
            }
        };

        let lasted = started.elapsed();
        info!(
            reason,
            close_code = ?close_code,
            close_reason = %close_reason,
            duration_s = lasted.as_secs(),
            undecodable_frames,
            ignored_frames,
            live_sync_failures,
            "LCU WebSocket session ended"
        );
        Ok(Some(lasted))
    }
}

#[cfg(test)]
mod tests;
