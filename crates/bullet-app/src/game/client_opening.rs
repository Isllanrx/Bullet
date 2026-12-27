use std::time::{Duration, Instant};

use bullet_core::phase::GamePhase;
use bullet_core::state::StateReceiver;
use tokio_util::sync::CancellationToken;
use tracing::debug;

const CLIENT_OPENING: Duration = Duration::from_secs(120);
const POLL: Duration = Duration::from_secs(1);

#[derive(Default)]
pub struct ClientOpening {
    seen_since: Option<Instant>,
}

impl ClientOpening {
    pub fn holds(&mut self, client_running: bool, now: Instant) -> bool {
        if !client_running {
            self.seen_since = None;
            return false;
        }
        let since = *self.seen_since.get_or_insert(now);
        now.duration_since(since) < CLIENT_OPENING
    }

    fn holds_in(&mut self, client_running: bool, phase: GamePhase, now: Instant) -> bool {
        self.holds(client_running, now) && phase == GamePhase::None
    }
}

#[must_use]
pub fn client_running() -> bool {
    bullet_platform::process::ProcessFinder::find_any_process(&["LeagueClient.exe"])
        .unwrap_or_else(|e| {
            debug!(error = %e, "Process list unavailable; the disk work does not wait for the client to open");
            None
        })
        .is_some()
}

pub async fn wait_opened(token: &CancellationToken, state: &StateReceiver) -> bool {
    let mut opening = ClientOpening::default();
    loop {
        let phase = state.borrow().phase;
        if !opening.holds_in(client_running(), phase, Instant::now()) {
            return !token.is_cancelled();
        }
        tokio::select! {
            () = token.cancelled() => return false,
            () = tokio::time::sleep(POLL) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_prewarm_leaves_the_disk_to_a_client_that_is_opening() {
        let start = Instant::now();
        let mut opening = ClientOpening::default();
        assert!(!opening.holds(false, start));
        assert!(opening.holds(true, start));
        assert!(opening.holds(true, start + CLIENT_OPENING - Duration::from_secs(1)));
        assert!(!opening.holds(true, start + CLIENT_OPENING));
    }

    #[test]
    fn a_client_opened_again_is_waited_for_again() {
        let start = Instant::now();
        let mut opening = ClientOpening::default();
        assert!(opening.holds(true, start));
        let settled = start + CLIENT_OPENING;
        assert!(!opening.holds(true, settled));
        assert!(!opening.holds(false, settled));
        assert!(opening.holds(true, settled + Duration::from_secs(1)));
    }

    #[test]
    fn a_player_already_going_to_a_match_is_not_kept_waiting() {
        let start = Instant::now();
        let mut opening = ClientOpening::default();
        assert!(opening.holds_in(true, GamePhase::None, start));
        assert!(!opening.holds_in(true, GamePhase::Lobby, start));
        assert!(!opening.holds_in(true, GamePhase::ChampSelect, start));
    }
}
