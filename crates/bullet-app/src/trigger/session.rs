use std::sync::{Mutex, MutexGuard, PoisonError};

use bullet_core::supervisor::Supervisor;
use tokio::sync::watch;

use super::*;

const CLEANUP_GAME_GRACE: Duration = Duration::from_secs(2);

pub(super) struct Cleanups {
    chain: Mutex<Chain>,
    pub(super) game_running: fn() -> bool,
}

struct Chain {
    tasks: Supervisor,
    last: Option<watch::Receiver<()>>,
}

async fn closed(last: Option<watch::Receiver<()>>) {
    if let Some(mut last) = last {
        while last.changed().await.is_ok() {}
    }
}

fn a_game_is_running() -> bool {
    ProcessFinder::find_any_process(&bullet_platform::game_version::GAME_EXES)
        .is_ok_and(|found| found.is_some())
}

impl Cleanups {
    pub(super) fn new() -> Self {
        Self {
            chain: Mutex::new(Chain {
                tasks: Supervisor::new(CancellationToken::new()),
                last: None,
            }),
            game_running: a_game_is_running,
        }
    }

    fn chain(&self) -> MutexGuard<'_, Chain> {
        self.chain.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn start(
        &self,
        running: Option<bullet_inject::overlay_process::OverlayProcess>,
        armed: Option<ArmedPatcher>,
        reason: &'static str,
    ) {
        if running.is_none() && armed.is_none() {
            return;
        }
        let (finished, this) = watch::channel(());
        let mut chain = self.chain();
        let previous = chain.last.replace(this);
        chain
            .tasks
            .spawn_oneshot("overlay-cleanup", move |_| async move {
                closed(previous).await;
                stop_patchers(running, armed, reason).await;
                drop(finished);
            });
    }

    pub(super) fn pending(&self) -> bool {
        let last = &self.chain().last;
        last.as_ref().is_some_and(|last| last.has_changed().is_ok())
    }

    pub(super) async fn idle(&self) {
        let last = self.chain().last.clone();
        closed(last).await;
    }

    pub(super) async fn ended(&self) {
        let Some(last) = self.chain().last.clone() else {
            return std::future::pending().await;
        };
        closed(Some(last)).await;
        if !self.pending() {
            self.chain().last = None;
        }
    }

    pub(super) async fn held_by_game(&self) {
        if self.pending() {
            tokio::time::sleep(CLEANUP_GAME_GRACE).await;
            while self.pending() {
                if (self.game_running)() {
                    return;
                }
                tokio::time::sleep(GAME_PROCESS_POLL).await;
            }
        }
        std::future::pending().await
    }
}

static NEXT_ARM_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

pub(super) fn next_arm_id() -> u64 {
    NEXT_ARM_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

pub(super) fn resume_for_reconnect(
    running: Option<bullet_inject::overlay_process::OverlayProcess>,
    wanted: WantedSkin,
    arm_id: u64,
    cleanups: &Cleanups,
) -> (
    Option<ArmedPatcher>,
    Option<bullet_inject::overlay_process::OverlayProcess>,
) {
    let mut running = running;
    if let Some(Err(exit_code)) = running.as_mut().map(|o| o.ready_for_next_game()) {
        warn!(
            exit_code,
            "The patcher exited with the game, or its files are being put back; the reconnect will build a new one"
        );
        cleanups.start(running.take(), None, "reconnect");
    }
    match (running, wanted) {
        (Some(overlay), WantedSkin::Skin(key)) => (
            Some(ArmedPatcher {
                overlay,
                key,
                armed_before_game: true,
                lcu_skin: None,
                arm_id,
                armed_at: std::time::Instant::now(),
            }),
            None,
        ),
        (running, _) => (None, running),
    }
}

#[derive(Default)]
pub(super) struct SessionFlags {
    pub(super) injected: bool,
    pub(super) tools_missing_reported: bool,
    pub(super) injection_off_reported: bool,
    pub(super) lcu_divergence_seen: Option<u32>,
    pub(super) failed_arm: Option<ArmKey>,
    pub(super) last_wanted: Option<WantedSkin>,
}

impl InjectionTrigger {
    pub(super) async fn adopt_lobby_arm(
        &self,
        patcher: &mut ArmedPatcher,
        key: ArmKey,
        mods: &bullet_core::mods::ModSelection,
    ) {
        patcher.key = key;
        patcher.lcu_skin = self.register_pick(key, mods).await;
        info!(
            arm_id = patcher.arm_id,
            champ_id = key.champ_id,
            entry_id = ?key.entry_id,
            registered = ?patcher.lcu_skin,
            "The patcher armed in the lobby serves this champion select; keeping it"
        );
    }
}

impl SessionFlags {
    pub(super) fn reset(&mut self) {
        self.injected = false;
        self.tools_missing_reported = false;
        self.injection_off_reported = false;
        self.lcu_divergence_seen = None;
        self.failed_arm = None;
        self.last_wanted = None;
    }

    pub(super) fn any_active(&self) -> bool {
        self.injected || self.tools_missing_reported || self.injection_off_reported
    }
}

pub(super) struct MatchClock {
    started: std::time::Instant,
    arm_id: Option<u64>,
}

pub(super) fn match_arm_id(clock: Option<&MatchClock>) -> u64 {
    clock.and_then(|clock| clock.arm_id).unwrap_or_default()
}

pub(super) fn begin_match(
    clock: &mut Option<MatchClock>,
    armed: Option<&ArmedPatcher>,
    phase: GamePhase,
) {
    let arm_id = armed.map(|a| a.arm_id);
    info!(
        phase = ?phase,
        pre_armed = armed.is_some(),
        "Game entered in-game phase; completing the injection"
    );
    match clock {
        Some(running) => running.arm_id = running.arm_id.or(arm_id),
        None => {
            bullet_app::host::log_resource_sample("game_start");
            *clock = Some(MatchClock {
                started: std::time::Instant::now(),
                arm_id,
            });
        }
    }
}

pub(super) fn end_match(clock: &mut Option<MatchClock>, phase: GamePhase, injected: bool) {
    let Some(ended) = clock.take() else {
        return;
    };
    info!(
        phase = ?phase,
        arm_id = ?ended.arm_id,
        injected,
        match_duration_ms = ended.started.elapsed().as_millis(),
        "Match ended; the injection session is reset"
    );
    bullet_app::host::log_resource_sample("game_exit");
    bullet_app::full_load::forget_covered();
}

pub(super) async fn stop_patchers(
    running: Option<bullet_inject::overlay_process::OverlayProcess>,
    armed: Option<ArmedPatcher>,
    reason: &'static str,
) {
    if running.is_none() && armed.is_none() {
        return;
    }
    let started = std::time::Instant::now();
    let arm_id = armed.as_ref().map(|a| a.arm_id);
    let was_running = running.is_some();
    if let Some(overlay) = running {
        overlay.shutdown().await;
    }
    if let Some(stale) = armed {
        stale.overlay.shutdown().await;
    }
    info!(
        reason,
        arm_id = ?arm_id,
        was_running,
        restore_ms = started.elapsed().as_millis(),
        "Patcher stopped and its overlay released"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_match_keeps_its_first_clock_and_ends_once() {
        let mut clock = None;
        begin_match(&mut clock, None, GamePhase::InProgress);
        let first = clock.as_ref().map(|c| c.started);
        begin_match(&mut clock, None, GamePhase::InProgress);
        assert_eq!(clock.as_ref().map(|c| c.started), first);
        assert_eq!(match_arm_id(clock.as_ref()), 0);
        end_match(&mut clock, GamePhase::EndOfGame, false);
        assert!(clock.is_none());
        end_match(&mut clock, GamePhase::EndOfGame, false);
        assert!(clock.is_none());
    }

    #[test]
    fn arm_ids_are_unique_and_increasing() {
        let first = next_arm_id();
        assert!(next_arm_id() > first);
    }
}
