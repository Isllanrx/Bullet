use super::plan::{WARM_DEBOUNCE, WarmReason, WarmTracker, predicted_picks};
use super::*;

pub(super) fn key(entry_id: u32) -> ArmKey {
    let none = bullet_core::mods::ModSelection::default();
    build_key(81, Some(entry_id), &none, None, 0).expect("a skin pick has a key")
}

pub(super) fn picked(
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

pub(super) fn custom(champions: &[u32]) -> bullet_core::mods::ModSelection {
    bullet_core::mods::ModSelection {
        skin: champions
            .iter()
            .map(|champion| (*champion, format!("mod-{champion}")))
            .collect(),
        ..Default::default()
    }
}

pub(super) fn mods_key(champ_id: u32, mods: &bullet_core::mods::ModSelection) -> ArmKey {
    build_key(champ_id, None, mods, None, 0).expect("a custom skin has a key")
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
        predicted_picks(&state),
        [(key(81_005), WarmReason::ChampSelect)]
    );
    let lobby = picked(GamePhase::Lobby, None, 81_005);
    assert_eq!(predicted_picks(&lobby), [(key(81_005), WarmReason::Lobby)]);
    let reconnect = picked(GamePhase::Reconnect, None, 81_005);
    assert_eq!(
        predicted_picks(&reconnect),
        [(key(81_005), WarmReason::Reconnect)]
    );
}

#[test]
fn a_custom_skin_over_the_base_skin_is_predicted() {
    let mut base = picked(GamePhase::ChampSelect, None, 81_000);
    base.mods = custom(&[81]);
    let wanted = [(mods_key(81, &base.mods), WarmReason::ChampSelect)];
    assert_eq!(predicted_picks(&base), wanted);
    let mut store_skin = picked(GamePhase::ChampSelect, None, 81_005);
    store_skin.mods = custom(&[81]);
    let arm = build_key(81, Some(81_005), &store_skin.mods, None, 0).expect("key");
    assert_eq!(
        predicted_picks(&store_skin),
        [(arm, WarmReason::ChampSelect)]
    );
}

#[test]
fn champions_with_a_custom_skin_are_planned_ahead_while_the_client_idles() {
    let mut state = picked(GamePhase::None, None, 81_005);
    assert!(
        predicted_picks(&state).is_empty(),
        "a store skin waits for the lobby"
    );
    state.mods = custom(&[60_081]);
    assert!(predicted_picks(&state).is_empty());
    state.mods = custom(&[7, 22, 54, 64, 68, 81, 103, 119, 238]);
    let picks = predicted_picks(&state);
    let champions: Vec<u32> = picks.iter().map(|(key, _)| key.champ_id).collect();
    assert_eq!(champions, [81, 7, 22, 54, 64, 68, 103, 119]);
    assert!(
        picks
            .iter()
            .all(|(key, reason)| key.entry_id.is_none() && *reason == WarmReason::Idle)
    );

    state.phase = GamePhase::Lobby;
    let lobby = predicted_picks(&state);
    assert_eq!(
        lobby.first(),
        Some(&(
            build_key(81, Some(81_005), &state.mods, None, 0).expect("key"),
            WarmReason::Lobby
        ))
    );
    let champions: Vec<u32> = lobby.iter().map(|(key, _)| key.champ_id).collect();
    assert_eq!(champions, [81, 7, 22, 54, 64, 68, 103, 119, 238]);
    state.phase = GamePhase::Reconnect;
    assert_eq!(predicted_picks(&state).len(), 1);
    state.phase = GamePhase::InProgress;
    assert!(predicted_picks(&state).is_empty());
    state.phase = GamePhase::None;
    state.lcu_connected = false;
    assert!(predicted_picks(&state).is_empty());
}

#[test]
fn a_teammate_skin_change_keeps_the_plans_made_while_idle() {
    let mut alone = picked(GamePhase::ChampSelect, None, 81_005);
    alone.mods = custom(&[7, 22]);
    let idle = |state: &bullet_core::state::AppState| -> Vec<ArmKey> {
        predicted_picks(state)
            .into_iter()
            .filter(|(_, reason)| *reason == WarmReason::Idle)
            .map(|(key, _)| key)
            .collect()
    };
    let keys = idle(&alone);
    assert_eq!(keys.len(), 2);
    let party = crate::trigger::tests::with_party(alone);
    assert_ne!(party_skins(&party).0.len(), 0);
    assert_eq!(idle(&party), keys);
}

#[test]
fn a_pick_that_returns_while_its_cancelled_warm_ends_is_started_again() {
    let mut tracker = WarmTracker::default();
    tracker.observe(Some(key(81_001)), false);
    assert!(tracker.observe(None, false).cancel_running);
    assert_eq!(tracker.observe(Some(key(81_001)), false).start, None);
    assert_eq!(tracker.finished(key(81_001), false), Some(key(81_001)));
}

#[test]
fn a_skipped_warm_is_tried_again_on_the_next_change() {
    let mut tracker = WarmTracker::default();
    tracker.observe(Some(key(81_001)), false);
    assert_eq!(tracker.finished(key(81_001), false), None);
    assert_eq!(tracker.observe(Some(key(81_001)), false).start, None);
    tracker.retry_later();
    assert_eq!(
        tracker.observe(Some(key(81_001)), false).start,
        Some(key(81_001))
    );
}

#[test]
fn warmed_picks_are_checked_again_after_the_game_or_the_mods_changed() {
    let mut tracker = WarmTracker::default();
    tracker.observe(Some(key(81_001)), false);
    tracker.finished(key(81_001), true);
    tracker.forget_warmed();
    assert_eq!(
        tracker.observe(Some(key(81_001)), false).start,
        Some(key(81_001))
    );
    tracker.forget_warmed();
    assert_eq!(
        tracker.observe(Some(key(81_001)), false),
        Default::default(),
        "a running warm-up is not started twice"
    );
}

#[test]
fn the_idle_queue_moves_past_a_planned_or_failed_champion() {
    let mods = custom(&[7, 22, 81]);
    let [first, second, third] =
        [7, 22, 81].map(|champion| (mods_key(champion, &mods), WarmReason::Idle));
    let picks = [first, second, third];
    let mut tracker = WarmTracker::default();
    assert_eq!(tracker.next_of(&picks), Some(first));
    assert_eq!(tracker.observe(Some(first.0), false).start, Some(first.0));
    assert_eq!(tracker.finished(first.0, true), None);
    assert_eq!(tracker.next_of(&picks), Some(second));
    tracker.gave_up(second.0);
    assert_eq!(tracker.next_of(&picks), Some(third));
    assert_eq!(tracker.observe(Some(third.0), false).start, Some(third.0));
    assert_eq!(tracker.finished(third.0, true), None);
    assert_eq!(tracker.next_of(&picks), None, "nothing is left to plan");
    tracker.stop();
    assert_eq!(
        tracker.next_of(&picks),
        Some(second),
        "after an arm only the failed plan is tried again; the warmed ones are not redone"
    );
}

#[test]
fn the_pick_on_screen_goes_first_and_a_planned_one_is_reported_once() {
    let mods = custom(&[7]);
    let on_screen = (key(81_005), WarmReason::ChampSelect);
    let idle = (mods_key(7, &mods), WarmReason::Idle);
    let picks = [on_screen, idle];
    let mut tracker = WarmTracker::default();
    assert_eq!(tracker.next_of(&picks), Some(on_screen));
    tracker.finished(on_screen.0, true);
    assert_eq!(tracker.next_of(&picks), Some(idle));
    tracker.finished(idle.0, true);
    assert_eq!(tracker.next_of(&picks), Some(on_screen));
    assert_eq!(
        tracker.observe(Some(on_screen.0), false).skipped,
        Some(on_screen.0)
    );
    let mut failed = WarmTracker::default();
    failed.gave_up(on_screen.0);
    assert_eq!(failed.next_of(&picks), Some(idle));
    assert_eq!(
        failed.next_of(&[on_screen]),
        None,
        "a pick that failed is not started again"
    );
}

#[test]
fn nothing_is_predicted_when_the_arm_path_owns_the_pick_or_there_is_nothing_to_build() {
    for state in [
        picked(GamePhase::ChampSelect, Some(81), 81_005),
        picked(GamePhase::ChampSelect, None, 81_000),
        picked(GamePhase::InProgress, None, 81_005),
    ] {
        assert!(predicted_picks(&state).is_empty(), "{:?}", state.phase);
    }
    let mut offline = picked(GamePhase::ChampSelect, None, 81_005);
    offline.lcu_connected = false;
    assert!(predicted_picks(&offline).is_empty());
}

#[tokio::test]
async fn a_real_arm_start_cancels_the_running_warm_and_waits_for_it() {
    let mut ahead = Ahead::new();
    ahead.tracker.observe(Some(key(81_007)), false);
    let seen = Arc::new(AtomicBool::new(false));
    let probe = Arc::clone(&seen);
    ahead.launch(key(81_007), move |signals| {
        Box::pin(async move {
            signals.token.cancelled().await;
            probe.store(signals.cancel.load(Ordering::SeqCst), Ordering::SeqCst);
            WarmEnd::Cancelled { started: true }
        })
    });
    tokio::time::timeout(Duration::from_secs(5), ahead.stop(None))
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
async fn an_arm_for_the_skin_being_warmed_lets_its_plan_finish_until_another_skin_is_armed() {
    let mut ahead = Ahead::new();
    ahead.tracker.observe(Some(key(81_007)), false);
    let flag = Arc::new(std::sync::Mutex::new(None));
    let seen = Arc::clone(&flag);
    ahead.launch(key(81_007), move |signals| {
        signals.planning.store(true, Ordering::SeqCst);
        *seen.lock().expect("flag") = Some(signals.cancel);
        Box::pin(std::future::pending())
    });
    let cancel = flag.lock().expect("flag").take().expect("cancel flag");
    let lobby = ArmKey {
        lobby: true,
        ..key(81_007)
    };
    ahead.stop(Some(lobby)).await;
    assert!(ahead.running.is_none());
    assert!(
        !cancel.load(Ordering::SeqCst),
        "the arm waits for this plan"
    );
    ahead.stop(Some(key(81_007))).await;
    assert!(!cancel.load(Ordering::SeqCst));
    ahead.stop(Some(key(81_009))).await;
    assert!(cancel.load(Ordering::SeqCst));
}

#[tokio::test]
async fn a_finished_warm_is_harvested_once() {
    let mut ahead = Ahead::new();
    ahead.launch(key(81_008), |_| {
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
    ahead.launch(pick, |_| Box::pin(std::future::pending()));
    let started = std::time::Instant::now();
    ahead.stop(None).await;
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
    ahead.launch(pick, |signals| {
        Box::pin(async move {
            signals.token.cancelled().await;
            WarmEnd::Cancelled { started: true }
        })
    });
    let started = std::time::Instant::now();
    ahead.stop(None).await;
    assert!(started.elapsed() < STOP_GRACE, "{:?}", started.elapsed());
    assert!(ahead.running.is_none());
}
