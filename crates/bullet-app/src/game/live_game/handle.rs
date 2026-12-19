use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use tokio::sync::watch;
use tracing::{debug, info, warn};

use super::{AllGameData, game_time_for};

#[derive(Debug, Clone, PartialEq)]
pub struct LiveSnapshot {
    pub observed_at: SystemTime,
    pub game_time: f64,
    pub champion: String,
    pub skin_id: i64,
    pub skin_name: String,
}

pub(super) type MatchHook = Box<dyn Fn(bool) + Send + Sync>;

#[derive(Clone)]
pub struct LiveGame {
    snapshot: Arc<Mutex<Option<LiveSnapshot>>>,
    on_match: Arc<Mutex<Option<MatchHook>>>,
    entered_epoch: Arc<watch::Sender<u64>>,
    in_live_game: Arc<AtomicBool>,
}

impl Default for LiveGame {
    fn default() -> Self {
        let (entered_epoch, _) = watch::channel(0u64);
        Self {
            snapshot: Arc::new(Mutex::new(None)),
            on_match: Arc::new(Mutex::new(None)),
            entered_epoch: Arc::new(entered_epoch),
            in_live_game: Arc::new(AtomicBool::new(false)),
        }
    }
}

impl std::fmt::Debug for LiveGame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LiveGame")
            .field("snapshot", &self.latest())
            .field("in_live_game", &self.is_in_live_game())
            .finish_non_exhaustive()
    }
}

impl LiveGame {
    #[must_use]
    pub fn latest(&self) -> Option<LiveSnapshot> {
        match self.snapshot.lock() {
            Ok(slot) => slot.clone(),
            Err(e) => {
                debug!(error = %e, "Live game snapshot lock poisoned; no snapshot");
                None
            }
        }
    }

    pub fn on_match(&self, hook: MatchHook) {
        match self.on_match.lock() {
            Ok(mut slot) => *slot = Some(hook),
            Err(e) => warn!(error = %e, "Match hook lock poisoned; the hook was not registered"),
        }
    }

    pub(super) fn match_changed(&self, playing: bool) {
        match self.on_match.lock() {
            Ok(slot) => {
                if let Some(hook) = slot.as_ref() {
                    hook(playing);
                }
            }
            Err(e) => {
                warn!(playing, error = %e, "Match hook lock poisoned; the hook was not called")
            }
        }
    }

    #[must_use]
    pub fn game_time_at(&self, when: SystemTime) -> Option<f64> {
        let snapshot = self.latest()?;
        game_time_for(&[(snapshot.observed_at, snapshot.game_time)], when)
    }

    #[must_use]
    pub fn entered_game_rx(&self) -> watch::Receiver<u64> {
        self.entered_epoch.subscribe()
    }

    #[must_use]
    pub fn is_in_live_game(&self) -> bool {
        self.in_live_game.load(Ordering::SeqCst)
    }

    pub fn notify_entered_game_for_test(&self) {
        self.in_live_game.store(true, Ordering::SeqCst);
        self.entered_epoch.send_modify(|v| *v = v.wrapping_add(1));
    }

    pub(super) fn mark_entered_game(&self, data: &AllGameData) {
        self.in_live_game.store(true, Ordering::SeqCst);
        self.entered_epoch.send_modify(|v| *v = v.wrapping_add(1));
        info!(
            mode = %data.mode,
            map = data.map,
            game_time = data.game_time,
            players = data.players.len(),
            "Live game confirmed: player entered the match"
        );
    }

    pub(super) fn clear_entered_game(&self) {
        self.in_live_game.store(false, Ordering::SeqCst);
    }

    pub(super) fn set(&self, snapshot: Option<LiveSnapshot>) {
        match self.snapshot.lock() {
            Ok(mut slot) => *slot = snapshot,
            Err(e) => {
                debug!(error = %e, "Live game snapshot lock poisoned; the snapshot was not stored")
            }
        }
    }
}

#[must_use]
pub fn has_entered_game(data: &AllGameData) -> bool {
    !data.players.is_empty()
        && (data.game_time > 0.0 || data.events.iter().any(|e| e.name == "GameStart"))
}
