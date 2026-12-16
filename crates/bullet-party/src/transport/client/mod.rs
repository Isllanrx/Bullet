use std::time::Duration;

use bullet_core::party::PartyStatus;
use bullet_core::state::{StateReceiver, StateSender, set_party_peers, set_party_status};
use chacha20poly1305::aead::Generate;
use futures_util::{SinkExt, StreamExt};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_util::sync::CancellationToken;
use tracing::{debug, error, info, warn};

use crate::crypto::{RoomCipher, room_id};
use crate::error::PartyError;
use crate::protocol::{Announcement, ClientMessage, announcement_from_state};
use crate::token::PartyToken;

mod doh;
mod link;
mod members;

use link::{Link, Loudness, connect_error_kind, deliver, ms, outage, relay_host};
use members::{MemberTracker, same_announcement_payload};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

const PING_INTERVAL: Duration = Duration::from_secs(30);

const SEND_TIMEOUT: Duration = Duration::from_secs(10);

const MAX_MESSAGE_BYTES: usize = 256 * 1024;

const CLOSE_REPLACED: u16 = 4000;

const CLOSE_ROOM_FULL: u16 = 4009;

const BACKOFF_MIN: Duration = Duration::from_secs(1);
const BACKOFF_MAX: Duration = Duration::from_secs(30);

const STABLE_SESSION: Duration = Duration::from_secs(60);

fn retry_backoff(backoff: Duration, session_lasted: Duration) -> Duration {
    if session_lasted >= STABLE_SESSION {
        BACKOFF_MIN
    } else {
        backoff
    }
}

enum SessionEnd {
    Cancelled,
    ClosedByRelay(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartyExit {
    Left,

    RoomFull,
}

pub struct PartyClient {
    relay_urls: Vec<String>,
    token: PartyToken,
    member_id: u64,
    state_tx: StateSender,
    state_rx: StateReceiver,
}

impl PartyClient {
    #[must_use]
    pub fn new(
        relay_url: String,
        token: PartyToken,
        member_id: u64,
        state_tx: StateSender,
        state_rx: StateReceiver,
    ) -> Self {
        Self {
            relay_urls: vec![relay_url],
            token,
            member_id,
            state_tx,
            state_rx,
        }
    }

    #[must_use]
    pub fn with_fallbacks(mut self, fallbacks: Vec<String>) -> Self {
        for url in fallbacks {
            if !url.is_empty() && !self.relay_urls.contains(&url) {
                self.relay_urls.push(url);
            }
        }
        self
    }

    pub async fn run(self, cancel: CancellationToken) -> PartyExit {
        let cipher = RoomCipher::new(self.token.key());
        let room_key = room_id(self.token.key());
        let room_prefix = room_key.get(..8).unwrap_or_default().to_owned();
        let mut backoff = BACKOFF_MIN;
        let mut link = Link::default();
        let mut relay_idx = 0usize;
        let mut tried_in_cycle = 0usize;
        let joined_at = tokio::time::Instant::now();

        info!(relay_host = %relay_host(&self.relay_urls[0]), room_prefix = %room_prefix, fallbacks = self.relay_urls.len().saturating_sub(1), "Party: joining the room");

        let exit = loop {
            let active_relay = &self.relay_urls[relay_idx];
            let url = format!("{active_relay}/room?key={room_key}");
            set_party_status(&self.state_tx, PartyStatus::Connecting);
            let started = tokio::time::Instant::now();
            let ended = self
                .session(&url, relay_idx, &cipher, &cancel, &mut link)
                .await;
            let lasted = started.elapsed();
            backoff = retry_backoff(backoff, lasted);
            if lasted >= STABLE_SESSION {
                tried_in_cycle = 0;
            }
            let reason = match ended {
                Ok(SessionEnd::Cancelled) => break PartyExit::Left,
                Err(PartyError::RoomFull) => {
                    warn!(status = link.status, attempt = link.down_attempts + 1, relay_host = %relay_host(active_relay), "Party: the relay refused us because the room is full; not retrying");
                    break PartyExit::RoomFull;
                }
                Ok(SessionEnd::ClosedByRelay(detail)) => detail,
                Err(e @ PartyError::Crypto(_)) => {
                    link.failure = Some("crypto");
                    error!(error = %e, "Party: could not seal our pick for the room");
                    e.to_string()
                }
                Err(e) => e.to_string(),
            };
            let reason = reason.replace(room_key.as_str(), &room_prefix);
            let close_kind = link.failure.unwrap_or("error");
            let (lasted_ms, loudness) = link.ended();
            let was_connected = lasted_ms.is_some();
            if let Some(lasted_ms) = lasted_ms {
                info!(lasted_ms, close_code = link.status, close_kind, reason = %reason, "Party: session ended");
            }
            set_party_peers(&self.state_tx, Vec::new());
            tried_in_cycle += 1;
            let from_host = relay_host(active_relay);
            if self.relay_urls.len() > 1 && tried_in_cycle < self.relay_urls.len() {
                relay_idx = (relay_idx + 1) % self.relay_urls.len();
                let to_host = relay_host(&self.relay_urls[relay_idx]);
                outage!(loudness, attempt = link.down_attempts, kind = close_kind, status = link.status, elapsed_ms = ms(lasted), tried_in_cycle, relay_count = self.relay_urls.len(), from_host, to_host, reason = %reason, "Party: relay unreachable; failing over to backup relay");
                continue;
            }
            tried_in_cycle = 0;
            if self.relay_urls.len() > 1 {
                relay_idx = (relay_idx + 1) % self.relay_urls.len();
            }
            let retry_in_ms = ms(backoff);
            if was_connected {
                outage!(loudness, retry_in_ms, relay_host = from_host, reason = %reason, "Party: lost the relay; reconnecting");
            } else {
                outage!(loudness, attempt = link.down_attempts, kind = close_kind, status = link.status, elapsed_ms = ms(lasted), retry_in_ms, relay_host = from_host, reason = %reason, "Party: the relay is unreachable; retrying");
            }
            set_party_status(&self.state_tx, PartyStatus::Error { reason });

            let jitter = u32::try_generate()
                .map(|r| Duration::from_millis(u64::from(r % 500)))
                .unwrap_or(Duration::ZERO);
            tokio::select! {
                () = cancel.cancelled() => break PartyExit::Left,
                () = tokio::time::sleep(backoff + jitter) => {}
            }
            backoff = (backoff * 2).min(BACKOFF_MAX);
        };

        set_party_peers(&self.state_tx, Vec::new());
        set_party_status(&self.state_tx, PartyStatus::Off);
        info!(
            ?exit,
            session_total_ms = ms(joined_at.elapsed()),
            reconnects = link.connects.saturating_sub(1),
            "Party: left the room"
        );
        exit
    }

    async fn session(
        &self,
        url: &str,
        relay_idx: usize,
        cipher: &RoomCipher,
        cancel: &CancellationToken,
        link: &mut Link,
    ) -> Result<SessionEnd, PartyError> {
        let config = WebSocketConfig::default()
            .max_message_size(Some(MAX_MESSAGE_BYTES))
            .max_frame_size(Some(MAX_MESSAGE_BYTES));
        let attempt = link.begin_attempt();
        let loud = link::loudness(attempt) != Loudness::Quiet;
        let started = tokio::time::Instant::now();
        let connect = doh::connect_with_doh_fallback(url, config, loud);
        let connected = tokio::select! {
            () = cancel.cancelled() => return Ok(SessionEnd::Cancelled),
            connected = tokio::time::timeout(CONNECT_TIMEOUT, connect) => connected,
        };
        let stream = match connected {
            Err(_) => {
                link.failure = Some("timeout");
                return Err(PartyError::Relay("connection timed out".into()));
            }
            Ok(Err(e)) => {
                let (kind, status) = connect_error_kind(&e);
                link.failure = Some(kind);
                link.status = status;
                if status == Some(409) {
                    return Err(PartyError::RoomFull);
                }
                return Err(PartyError::Relay(e.to_string()));
            }
            Ok(Ok(stream)) => stream,
        };
        let (mut write, mut read) = stream.split();
        let send = |m: &ClientMessage| -> Result<Message, PartyError> {
            Ok(Message::Text(serde_json::to_string(m)?.into()))
        };
        deliver(
            &mut write,
            send(&ClientMessage::Join {
                summoner_id: self.member_id,
                summoner_name: String::new(),
            })?,
            SEND_TIMEOUT,
        )
        .await?;
        let connect_ms = ms(started.elapsed());
        let first = link.connects == 0;
        let down_ms = link.connected();
        if first {
            info!(
                attempt,
                connect_ms,
                relay_host = relay_host(url),
                relay_idx,
                "Party: connected to the room"
            );
        } else {
            info!(
                attempt,
                connect_ms,
                down_ms,
                relay_host = relay_host(url),
                relay_idx,
                "Party: reconnected to the room"
            );
        }

        let mut state_rx = self.state_rx.clone();
        let mut announced: Option<Option<Announcement>> = None;
        let mut next_seq: u64 = 1;
        let mut tracker = MemberTracker::default();
        let mut last_members: Option<String> = None;
        let mut sharing = state_rx.borrow().party_share;
        let mut ping = tokio::time::interval(PING_INTERVAL);
        ping.tick().await;
        let mut last_heard = tokio::time::Instant::now();

        loop {
            let mut current =
                announcement_from_state(&state_rx.borrow_and_update(), self.member_id);
            let changed_pick = match announced.as_ref() {
                None => true,
                Some(prev) => !same_announcement_payload(prev.as_ref(), current.as_ref()),
            };
            if changed_pick {
                let skin = match current.as_mut() {
                    Some(a) => {
                        a.seq = next_seq;
                        next_seq = next_seq.saturating_add(1);
                        Some(a.seal(cipher)?)
                    }
                    None => None,
                };
                deliver(
                    &mut write,
                    send(&ClientMessage::Skin { skin })?,
                    SEND_TIMEOUT,
                )
                .await?;
                info!(
                    champion_id = ?current.as_ref().map(|a| a.champion_id),
                    skin_id = ?current.as_ref().map(|a| a.skin_id),
                    chroma_id = ?current.as_ref().and_then(|a| a.chroma_id),
                    seq = ?current.as_ref().map(|a| a.seq),
                    "Party: our pick announced to the room"
                );
                announced = Some(current);
            }

            tokio::select! {
                () = cancel.cancelled() => {
                    let leaving = tokio::time::Instant::now();
                    if let Ok(leave) = send(&ClientMessage::Leave) {
                        // ignore-ok: leaving on shutdown; a failed send means the socket is already gone
                        let _ = deliver(&mut write, leave, SEND_TIMEOUT).await;
                    }
                    // ignore-ok: same as above, the close handshake is courtesy
                    let _ = tokio::time::timeout(SEND_TIMEOUT, write.close()).await;
                    debug!(elapsed_ms = ms(leaving.elapsed()), "Party: leave sent to the relay");
                    return Ok(SessionEnd::Cancelled);
                }
                _ = ping.tick() => {
                    let silent = last_heard.elapsed();
                    if silent > PING_INTERVAL * 2 {
                        warn!(silent_ms = ms(silent), ping_interval_ms = ms(PING_INTERVAL), "Party: the relay stopped answering");
                        link.failure = Some("heartbeat_timeout");
                        return Err(PartyError::Relay("the relay stopped answering".into()));
                    }
                    deliver(&mut write, Message::Text("ping".into()), SEND_TIMEOUT).await?;
                }
                changed = state_rx.changed() => {
                    if changed.is_err() {
                        return Ok(SessionEnd::Cancelled);
                    }
                    let now_sharing = state_rx.borrow().party_share;
                    if now_sharing != sharing {
                        sharing = now_sharing;
                        if let Some(text) = &last_members {
                            tracker.apply_or_note(text, cipher, self.member_id, &self.state_rx, &self.state_tx);
                        }
                    }
                }
                incoming = read.next() => {
                    match incoming {
                        Some(Ok(Message::Text(text))) => {
                            last_heard = tokio::time::Instant::now();
                            if text == "pong" {
                                continue;
                            }
                            tracker.apply_or_note(&text, cipher, self.member_id, &self.state_rx, &self.state_tx);
                            last_members = Some(text.to_string());
                        }
                        Some(Ok(Message::Close(frame))) => return closed_by_relay(frame.as_ref(), link),
                        None => {
                            link.failure = Some("no_close_frame");
                            return Ok(SessionEnd::ClosedByRelay("connection closed without a close frame".into()));
                        }
                        Some(Ok(Message::Pong(_))) => last_heard = tokio::time::Instant::now(),
                        Some(Ok(other)) => {
                            debug!(kind = ?other, "Party: unexpected frame from the relay; ignored");
                        }
                        Some(Err(e)) => {
                            link.failure = Some("read_error");
                            return Err(PartyError::Relay(e.to_string()));
                        }
                    }
                }
            }
        }
    }
}

fn closed_by_relay(frame: Option<&CloseFrame>, link: &mut Link) -> Result<SessionEnd, PartyError> {
    link.failure = Some("relay_close");
    let Some(frame) = frame else {
        return Ok(SessionEnd::ClosedByRelay("closed by the relay".into()));
    };
    let code = u16::from(frame.code);
    link.status = Some(code);
    if frame.code == CloseCode::Library(CLOSE_ROOM_FULL) {
        link.failure = Some("room_full");
        return Err(PartyError::RoomFull);
    }
    let note = if frame.code == CloseCode::Library(CLOSE_REPLACED) {
        link.failure = Some("replaced");
        "another connection of this member replaced this one"
    } else {
        "closed by the relay"
    };
    Ok(SessionEnd::ClosedByRelay(format!(
        "{note} (code {code}, reason {:?})",
        frame.reason.as_str()
    )))
}

#[cfg(test)]
mod tests;
