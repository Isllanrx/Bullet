use std::time::{Duration, Instant};

use bullet_core::phase::GamePhase;
use bullet_core::state::{StateSender, clear_for_new_game, set_lcu_connected, set_phase};
use bullet_platform::process::ProcessFinder;
use tracing::{debug, info};

pub(super) const ABANDONED_AFTER: Duration = Duration::from_secs(120);
const GAME_POLL: Duration = Duration::from_secs(1);

#[derive(Debug, Default)]
pub(super) struct HeldMatch {
    match_id: Option<u64>,
    looked_up_in: Option<GamePhase>,
    quiet_since: Option<Instant>,
}

pub(super) fn belongs_to_a_match(phase: GamePhase) -> bool {
    phase.is_champ_select() || phase.is_in_game()
}

impl HeldMatch {
    pub(super) fn needs_match_id(&mut self, phase: GamePhase) -> bool {
        if phase.is_between_matches() || phase.is_before_champ_select() {
            self.match_id = None;
        }
        if !belongs_to_a_match(phase) {
            self.looked_up_in = None;
            return false;
        }
        let first_look = self.looked_up_in.replace(phase) != Some(phase);
        first_look && self.match_id.is_none()
    }

    pub(super) fn learned(&mut self, match_id: Option<u64>) {
        self.match_id = match_id.or(self.match_id);
    }

    pub(super) fn disconnected(&mut self, state_tx: &StateSender, now: Instant) {
        set_lcu_connected(state_tx, false);
        self.looked_up_in = None;
        if state_tx.borrow().phase != GamePhase::None {
            self.quiet_since.get_or_insert(now);
        }
    }

    pub(super) fn reconnected(
        &mut self,
        state_tx: &StateSender,
        phase: Option<GamePhase>,
        match_id: Option<u64>,
    ) {
        self.quiet_since = None;
        let other_match = matches!((self.match_id, match_id), (Some(a), Some(b)) if a != b);
        let held = state_tx.borrow().phase;
        if held != GamePhase::None && (other_match || phase == Some(GamePhase::None)) {
            info!(held = ?held, phase = ?phase, other_match, "What was held through the disconnect is over; clearing it");
            clear_for_new_game(state_tx);
        }
        self.learned(match_id);
        if let Some(phase) = phase {
            self.needs_match_id(phase);
        }
    }

    pub(super) fn expire(
        &mut self,
        state_tx: &StateSender,
        now: Instant,
        client_closed: bool,
        game_running: impl FnOnce() -> bool,
    ) {
        let Some(since) = self.quiet_since else {
            return;
        };
        let held = state_tx.borrow().phase;
        let left_champ_select = client_closed && held.is_champ_select();
        if game_running() {
            self.quiet_since = Some(now);
        } else if left_champ_select || now.duration_since(since) >= ABANDONED_AFTER {
            info!(
                held = ?held,
                client_closed,
                waited_s = now.duration_since(since).as_secs(),
                "The League Client is gone and no game is running; clearing the match state"
            );
            clear_for_new_game(state_tx);
            *self = Self::default();
        }
    }
}

fn runs_alone(state_tx: &StateSender) -> bool {
    let state = state_tx.borrow();
    !state.lcu_connected && state.phase.is_champ_select()
}

pub(super) async fn follow_the_game(state_tx: &StateSender) {
    follow(state_tx, GAME_POLL, game_started).await;
}

pub(super) async fn follow(state_tx: &StateSender, every: Duration, running: fn() -> bool) {
    loop {
        tokio::time::sleep(every).await;
        if !runs_alone(state_tx) {
            continue;
        }
        let started = tokio::task::spawn_blocking(running).await.unwrap_or(false);
        if started && runs_alone(state_tx) {
            info!(
                "The game started while the League Client was not answering; the match goes on from champion select"
            );
            set_phase(state_tx, GamePhase::InProgress);
        }
    }
}

fn game_started() -> bool {
    ProcessFinder::find_running_game_instances(&bullet_platform::game_version::GAME_EXES)
        .is_ok_and(|found| !found.is_empty())
}

pub(super) fn game_running() -> bool {
    match ProcessFinder::find_running_game_instances(&bullet_platform::game_version::GAME_EXES) {
        Ok(found) => !found.is_empty(),
        Err(e) => {
            debug!(error = %e, "Could not list running games; keeping the match state");
            true
        }
    }
}
