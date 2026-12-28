use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use bullet_core::phase::GamePhase;
use bullet_core::state::StateReceiver;
use serde_json::Value;
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, warn};

const LIVE_URL: &str = "https://127.0.0.1:2999/liveclientdata/allgamedata";
const PRE_ENTRY_POLL_EVERY: Duration = Duration::from_secs(1);
const POLL_EVERY: Duration = Duration::from_secs(5);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(2);
const GAME_LOG_SETTLE: Duration = Duration::from_secs(8);
const MAX_GAME_LOG_BYTES: u64 = 64 * 1024 * 1024;
const MAX_MATCH_SCREENSHOTS: usize = 12;
const KEPT_AUTOMATIC_EXPORTS: usize = 5;
const MAX_LOGGED_ERRORS: usize = 30;
const SILENT_POLLS_BEFORE_WARNING: u32 = 30;
const STILL_LOADING: &str = "the game is still loading";

static LOOKUP_FAILURE_LOGGED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

#[derive(Default)]
struct MatchWatch {
    started: Option<SystemTime>,
    timeline: Vec<(SystemTime, f64)>,
    last_players: Vec<Player>,
    last_event: i64,
    polls: u32,
    answered: u32,
    entered_game: bool,
    roster_logged: bool,
    warned_event_ids: bool,
    warned_silence: bool,
    recorded_result: bool,
    last_error: Option<String>,
}

impl MatchWatch {
    fn is_silent(&self, error: &str) -> bool {
        self.polls >= SILENT_POLLS_BEFORE_WARNING
            && self.answered == 0
            && !self.warned_silence
            && error != STILL_LOADING
    }

    fn observe(
        &mut self,
        data: &AllGameData,
        live: &LiveGame,
        now: SystemTime,
        selected_skin_id: Option<u32>,
    ) {
        self.answered += 1;
        self.timeline.push((now, data.game_time));
        if !self.entered_game && has_entered_game(data) {
            self.entered_game = true;
            live.mark_entered_game(data);
        }
        if !self.roster_logged {
            if data.players.is_empty() {
                return self.finish(data, live, now, selected_skin_id);
            }
            self.roster_logged = true;
            if !data.players.iter().any(|p| p.local) {
                warn!(
                    players = data.players.len(),
                    "Live game data: none of the players is the local one; the skin marks will lack champion and skin"
                );
            }
            info!(
                mode = %data.mode,
                map = data.map,
                game_time = data.game_time,
                players = ?data.players.iter().map(describe).collect::<Vec<_>>(),
                "Live game data: roster and skins as the game reports them"
            );
        } else {
            for now in &data.players {
                let same = |p: &&Player| p.team == now.team && p.champion == now.champion;
                let unique = data.players.iter().filter(same).count() == 1
                    && self.last_players.iter().filter(same).count() == 1;
                let before = self.last_players.iter().find(same).filter(|_| unique);
                if let Some(before) =
                    before.filter(|b| b.skin_id != now.skin_id || b.skin_name != now.skin_name)
                {
                    warn!(
                        game_time = data.game_time,
                        local = now.local,
                        from = %describe(before),
                        to = %describe(now),
                        "Live game data: a skin changed during the match"
                    );
                }
            }
        }
        self.finish(data, live, now, selected_skin_id);
    }

    fn finish(
        &mut self,
        data: &AllGameData,
        live: &LiveGame,
        now: SystemTime,
        selected_skin_id: Option<u32>,
    ) {
        if !self.warned_event_ids && data.events.iter().any(|e| e.id < 0) {
            self.warned_event_ids = true;
            warn!(
                events = data.events.len(),
                "Live game data: events arrived without an EventID; they are not listed"
            );
        }
        let seen = self.last_event;
        for event in data.events.iter().filter(|e| e.id > seen) {
            if matches!(event.name.as_str(), "GameStart" | "GameEnd") {
                info!(event = %event.name, event_time = event.time, "Live game event");
            } else {
                debug!(
                    event = %event.name,
                    event_time = event.time,
                    killer = ?event.killer,
                    victim = ?event.victim,
                    "Live game event"
                );
            }
            if !self.recorded_result && event.name == "GameEnd" {
                let won = match event.result.as_deref() {
                    Some("Win") => Some(true),
                    Some("Lose") => Some(false),
                    _ => None,
                };
                if let Some(won) = won {
                    self.recorded_result = true;
                    if let Ok(state_dir) = bullet_platform::paths::state_dir() {
                        let local = data.players.iter().find(|p| p.local);
                        let champ = local.map(|p| p.champion.as_str()).unwrap_or_default();
                        let skin_name = local.map(|p| p.skin_name.as_str()).unwrap_or_default();
                        let skin_id = selected_skin_id.unwrap_or(0);
                        crate::game::stats::record_match(
                            &state_dir, skin_id, champ, skin_name, won,
                        );
                    }
                }
            }
        }
        self.last_event = data.events.iter().map(|e| e.id).fold(seen, i64::max);
        self.last_players = data.players.clone();
        live.set(data.players.iter().find(|p| p.local).map(|p| LiveSnapshot {
            observed_at: now,
            game_time: data.game_time,
            champion: p.champion.clone(),
            skin_id: p.skin_id,
            skin_name: p.skin_name.clone(),
        }));
    }
}

async fn poll(client: &reqwest::Client) -> Result<AllGameData, String> {
    let response = client
        .get(LIVE_URL)
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Err(STILL_LOADING.to_owned());
    }
    if !response.status().is_success() {
        return Err(format!("HTTP {}", response.status()));
    }
    let json: Value = response.json().await.map_err(|e| e.to_string())?;
    parse_all_game_data(&json).ok_or_else(|| "unexpected shape".to_owned())
}

fn local_client() -> reqwest::Result<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(REQUEST_TIMEOUT)
        .danger_accept_invalid_certs(true)
        .no_proxy()
        .build()
}

pub async fn run(
    mut state_rx: StateReceiver,
    game_dir: PathBuf,
    logs_dir: Option<PathBuf>,
    live: LiveGame,
    token: CancellationToken,
) {
    let client = match local_client() {
        Ok(client) => client,
        Err(e) => {
            warn!(error = %e, "Live game data off: the local HTTP client could not be created");
            return;
        }
    };
    let mut watch: Option<MatchWatch> = None;
    loop {
        let phase = state_rx.borrow_and_update().phase;
        let in_game = match_running(phase, game_alive);
        match (&mut watch, in_game) {
            (None, true) => {
                watch = Some(MatchWatch {
                    started: Some(SystemTime::now()),
                    last_event: -1,
                    ..MatchWatch::default()
                });
                let pid = bullet_platform::process::ProcessFinder::find_any_process(
                    &bullet_platform::game_version::GAME_EXES,
                )
                .ok()
                .flatten();
                info!(pid = ?pid, phase = ?phase, "Match started; reading the game's local live data every 5 s");
                live.match_changed(true);
            }
            (Some(current), false) => {
                info!(
                    duration_s = current
                        .started
                        .and_then(|at| at.elapsed().ok())
                        .map_or(0, |d| d.as_secs()),
                    events = current.last_event.max(-1) + 1,
                    polls = current.polls,
                    answered = current.answered,
                    last_error = current.last_error.as_deref().unwrap_or(""),
                    "Match ended; live game data stopped"
                );
                live.match_changed(false);
                live.clear_entered_game();
                live.set(None);
                let since = current.started.unwrap_or(SystemTime::UNIX_EPOCH);
                let timeline = std::mem::take(&mut current.timeline);
                watch = None;
                tokio::select! {
                    _ = token.cancelled() => {
                        debug!("Bullet is closing; the post-match game log report is skipped");
                        break;
                    }
                    () = tokio::time::sleep(GAME_LOG_SETTLE) => {}
                }
                let dir = game_dir.clone();
                let logs = logs_dir.clone();
                if let Err(e) = tokio::task::spawn_blocking(move || {
                    close_match(&dir, logs.as_deref(), since, &timeline)
                })
                .await
                {
                    warn!(error = %e, "Game log reading task failed");
                }
            }
            _ => {}
        }
        if let Some(current) = &mut watch {
            current.polls += 1;
            let picked = {
                let st = state_rx.borrow();
                st.overlay_target
                    .as_ref()
                    .map(|t| t.chroma_id.unwrap_or(t.skin_id))
                    .or(st.selected_skin_id)
            };
            match poll(&client).await {
                Ok(data) => current.observe(&data, &live, SystemTime::now(), picked),
                Err(e) => {
                    debug!(error = %e, "Live game data not available yet");
                    if current.is_silent(&e) {
                        current.warned_silence = true;
                        warn!(polls = current.polls, error = %e, "Live game data has not answered since the match started");
                    }
                    current.last_error = Some(e);
                }
            }
        }
        let poll_interval = if watch.as_ref().is_some_and(|w| !w.entered_game) {
            PRE_ENTRY_POLL_EVERY
        } else {
            POLL_EVERY
        };
        tokio::select! {
            _ = token.cancelled() => break,
            changed = state_rx.changed() => {
                if changed.is_err() {
                    break;
                }
            }
            () = tokio::time::sleep(poll_interval), if watch.is_some() || phase == GamePhase::Reconnect => {}
        }
    }
}

#[must_use]
pub fn match_running(phase: GamePhase, game_alive: impl FnOnce() -> bool) -> bool {
    match phase {
        GamePhase::Reconnect => game_alive(),
        other => other.is_in_game(),
    }
}

fn game_alive() -> bool {
    match bullet_platform::process::ProcessFinder::find_any_process(
        &bullet_platform::game_version::GAME_EXES,
    ) {
        Ok(found) => {
            LOOKUP_FAILURE_LOGGED.store(false, std::sync::atomic::Ordering::Relaxed);
            found.is_some()
        }
        Err(e) => {
            if LOOKUP_FAILURE_LOGGED.swap(true, std::sync::atomic::Ordering::Relaxed) {
                debug!(error = %e, "Game process lookup still failing; the match is treated as still running");
            } else {
                warn!(error = %e, "Game process lookup failed; the match is treated as still running");
            }
            true
        }
    }
}

mod data;
mod handle;
mod logs;

use data::describe;
pub use data::{
    AllGameData, GameEvent, Player, format_game_time, game_time_for, parse_all_game_data,
};
pub use handle::{LiveGame, LiveSnapshot, has_entered_game};
use logs::close_match;
pub use logs::{GameLogFacts, game_logs_dir, match_screenshots, parse_game_log};

#[cfg(test)]
mod tests;
