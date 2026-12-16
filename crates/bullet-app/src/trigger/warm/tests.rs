use super::plan::{WARM_DEBOUNCE, WarmReason, WarmTracker, predicted_pick};
use super::*;

fn key(entry_id: u32) -> ArmKey {
    let none = bullet_core::mods::ModSelection::default();
    build_key(81, Some(entry_id), &none, None, 0).expect("a skin pick has a key")
}

fn picked(
    phase: GamePhase,
    champion_id: Option<u32>,
    skin_id: u32,
) -> bullet_core::state::AppState {
    bullet_core::state::AppState {
        phase,
        lcu_connected: true,
        champion_id,
        overlay_target: Some(bullet_core::overlay::OverlayTarget {
            champion_id: 81,
            skin_id,
            chroma_id: None,
        }),
        ..Default::default()
    }
}

#[test]
fn the_first_pick_starts_one_warm_and_repeating_it_does_nothing() {
    let mut tracker = WarmTracker::default();
    let step = tracker.observe(Some(key(81_005)), false);
    assert_eq!(step.start, Some(key(81_005)));
    assert!(!step.cancel_running);
    assert_eq!(
        tracker.observe(Some(key(81_005)), false),
        Default::default()
    );
}

#[test]
fn the_latest_pick_wins_and_runs_only_after_the_cancelled_one_ends() {
    let mut tracker = WarmTracker::default();
    tracker.observe(Some(key(81_001)), false);
    let second = tracker.observe(Some(key(81_002)), false);
    assert!(second.cancel_running);
    assert_eq!(second.start, None, "one warm at a time");
    let third = tracker.observe(Some(key(81_003)), false);
    assert!(third.cancel_running);
    assert_eq!(tracker.finished(key(81_001), false), Some(key(81_003)));
    assert_eq!(tracker.finished(key(81_003), true), None);
}

#[test]
fn a_busy_arm_cancels_the_warm_and_an_idle_return_starts_it_again() {
    let mut tracker = WarmTracker::default();
    tracker.observe(Some(key(81_004)), false);
    let busy = tracker.observe(Some(key(81_004)), true);
    assert!(busy.cancel_running);
    assert_eq!(busy.start, None);
    assert_eq!(tracker.finished(key(81_004), false), None);
    assert_eq!(
        tracker.observe(Some(key(81_004)), false).start,
        Some(key(81_004))
    );
}

#[test]
fn a_pick_already_warmed_is_skipped_not_recomputed() {
    let mut tracker = WarmTracker::default();
    tracker.observe(Some(key(81_006)), false);
    tracker.finished(key(81_006), true);
    tracker.observe(None, false);
    let again = tracker.observe(Some(key(81_006)), false);
    assert_eq!(again.skipped, Some(key(81_006)));
    assert_eq!(again.start, None);
}

#[test]
fn a_real_arm_start_drops_the_queued_pick() {
    let mut tracker = WarmTracker::default();
    tracker.observe(Some(key(81_001)), false);
    tracker.observe(Some(key(81_002)), false);
    assert!(tracker.stop(), "a warm is running and must be stopped");
    assert_eq!(tracker.finished(key(81_001), false), None);
    assert!(!tracker.stop());
}

#[test]
fn the_warm_debounce_outlasts_the_arm_debounce_so_a_scheduled_arm_always_wins() {
    assert!(WARM_DEBOUNCE > ARM_DEBOUNCE);
    assert!(WARM_DEBOUNCE > INITIAL_ARM_DEBOUNCE);
}

#[test]
fn a_skin_chosen_before_the_champion_is_known_is_predicted() {
    let state = picked(GamePhase::ChampSelect, None, 81_005);
    assert_eq!(
        predicted_pick(&state),
        Some((key(81_005), WarmReason::ChampSelect))
    );
    let lobby = picked(GamePhase::Lobby, None, 81_005);
    assert_eq!(predicted_pick(&lobby).map(|p| p.1), Some(WarmReason::Lobby));
    let reconnect = picked(GamePhase::Reconnect, None, 81_005);
    assert_eq!(
        predicted_pick(&reconnect).map(|p| p.1),
        Some(WarmReason::Reconnect)
    );
}

#[test]
fn nothing_is_predicted_when_the_arm_path_owns_the_pick_or_there_is_nothing_to_build() {
    assert_eq!(
        predicted_pick(&picked(GamePhase::ChampSelect, Some(81), 81_005)),
        None
    );
    assert_eq!(
        predicted_pick(&picked(GamePhase::ChampSelect, None, 81_000)),
        None
    );
    assert_eq!(
        predicted_pick(&picked(GamePhase::InProgress, None, 81_005)),
        None
    );
    let mut offline = picked(GamePhase::ChampSelect, None, 81_005);
    offline.lcu_connected = false;
    assert_eq!(predicted_pick(&offline), None);
}

#[tokio::test]
async fn a_real_arm_start_cancels_the_running_warm_and_waits_for_it() {
    let mut ahead = Ahead::new();
    ahead.tracker.observe(Some(key(81_007)), false);
    let seen = Arc::new(AtomicBool::new(false));
    let probe = Arc::clone(&seen);
    ahead.launch(key(81_007), move |token, cancel| {
        Box::pin(async move {
            token.cancelled().await;
            probe.store(cancel.load(Ordering::SeqCst), Ordering::SeqCst);
            WarmEnd::Cancelled { started: true }
        })
    });
    tokio::time::timeout(Duration::from_secs(5), ahead.stop())
        .await
        .expect("stop returns once the warm has ended");
    assert!(
        seen.load(Ordering::SeqCst),
        "the blocking cancel flag is set"
    );
    assert!(ahead.running.is_none());
    assert!(!ahead.tracker.stop());
}

#[tokio::test]
async fn a_finished_warm_is_harvested_once() {
    let mut ahead = Ahead::new();
    ahead.launch(key(81_008), |_, _| {
        Box::pin(async { WarmEnd::Skipped("provider") })
    });
    let done = ahead.next_done().await;
    assert_eq!(done.key, key(81_008));
    assert!(ahead.running.is_none());
    let idle = tokio::time::timeout(Duration::from_millis(20), ahead.next_done()).await;
    assert!(idle.is_err(), "nothing left to wait for");
}

#[tokio::test]
async fn stopping_a_warm_never_waits_on_a_task_that_ignores_its_cancel() {
    let mut ahead = Ahead::new();
    let pick = key(81_005);
    assert_eq!(ahead.tracker.observe(Some(pick), false).start, Some(pick));
    ahead.launch(pick, |_, _| Box::pin(std::future::pending()));
    let started = std::time::Instant::now();
    ahead.stop().await;
    assert!(
        started.elapsed() < STOP_GRACE * 4,
        "{:?}",
        started.elapsed()
    );
    assert!(ahead.running.is_none());
    assert!(
        !ahead.tracker.stop(),
        "the dropped warm no longer counts as running"
    );
}

#[tokio::test]
async fn stopping_a_warm_that_honours_its_cancel_returns_at_once() {
    let mut ahead = Ahead::new();
    let pick = key(81_006);
    assert_eq!(ahead.tracker.observe(Some(pick), false).start, Some(pick));
    ahead.launch(pick, |token, _| {
        Box::pin(async move {
            token.cancelled().await;
            WarmEnd::Cancelled { started: true }
        })
    });
    let started = std::time::Instant::now();
    ahead.stop().await;
    assert!(started.elapsed() < STOP_GRACE, "{:?}", started.elapsed());
    assert!(ahead.running.is_none());
}
