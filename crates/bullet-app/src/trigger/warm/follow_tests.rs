use super::plan::{predicted_picks, settle_left};
use super::tests::{custom, key, picked};
use super::*;

fn warm(ahead: &mut Ahead<'_>, pick: ArmKey, planning: bool) -> Arc<AtomicBool> {
    assert_eq!(ahead.tracker.observe(Some(pick), false).start, Some(pick));
    let mut cancel = None;
    ahead.launch(pick, |signals| {
        signals.planning.store(planning, Ordering::SeqCst);
        cancel = Some(Arc::clone(&signals.cancel));
        Box::pin(async move {
            signals.token.cancelled().await;
            WarmEnd::Cancelled { started: true }
        })
    });
    cancel.expect("the warm-up got its signals")
}

fn lobby(pick: ArmKey) -> ArmKey {
    ArmKey {
        lobby: true,
        ..pick
    }
}

fn hovering(champion: u32, skin_id: u32) -> bullet_core::state::AppState {
    let mut state = picked(GamePhase::ChampSelect, None, skin_id);
    state.hovered_champion = Some(champion);
    state.hovered_skin = state.overlay_target.take();
    state
}

#[test]
fn the_saved_skin_of_a_hovered_champion_is_prepared_before_the_lock() {
    let state = hovering(81, 81_005);
    assert_eq!(
        predicted_picks(&state),
        [(key(81_005), WarmReason::ChampSelect)]
    );
    assert_eq!(wanted_skin_when(&state, true), WantedSkin::Nothing);
    let mut lobby = hovering(81, 81_005);
    lobby.phase = GamePhase::Lobby;
    assert!(predicted_picks(&lobby).is_empty());
}

#[test]
fn a_locked_champion_is_armed_at_once_with_its_saved_skin() {
    let mut state = hovering(81, 81_005);
    state.hovered_champion = None;
    state.champion_id = Some(81);
    state.selected_skin_id = Some(81_000);
    let saved = WantedSkin::Skin(key(81_005));
    assert_eq!(wanted_skin_when(&state, true), saved);
    state.selected_skin_id = Some(81_003);
    assert_eq!(
        wanted_skin_when(&state, true),
        WantedSkin::Nothing,
        "a skin picked in the client wins"
    );
    state.selected_skin_id = Some(81_000);
    state.champion_id = Some(22);
    assert_eq!(wanted_skin_when(&state, true), WantedSkin::Nothing);
    state.champion_id = Some(81);
    state.hovered_skin = None;
    assert_eq!(wanted_skin_when(&state, true), WantedSkin::Nothing);
}

#[tokio::test]
async fn an_arm_waiting_its_turn_keeps_the_warm_up_of_its_own_skin() {
    let mut ahead = Ahead::new();
    let pick = key(81_005);
    let cancel = warm(&mut ahead, pick, true);
    let step = ahead.follow(None, true, Some(lobby(pick)));
    assert_eq!(step, WarmStep::default());
    assert!(!cancel.load(Ordering::SeqCst));
    ahead.stop(Some(lobby(pick))).await;
    assert!(ahead.running.is_none());
    assert!(ahead.taken_over.is_some(), "the arm takes the plan over");
    assert!(!cancel.load(Ordering::SeqCst));
}

#[tokio::test]
async fn an_arm_waiting_for_another_skin_stops_the_warm_up() {
    let mut ahead = Ahead::new();
    let cancel = warm(&mut ahead, key(81_005), true);
    let step = ahead.follow(None, true, Some(key(81_009)));
    assert!(step.cancel_running);
    assert!(cancel.load(Ordering::SeqCst));
}

#[tokio::test]
async fn a_warm_up_that_is_not_planning_yet_is_not_handed_to_the_arm() {
    let mut ahead = Ahead::new();
    let pick = key(81_005);
    let cancel = warm(&mut ahead, pick, false);
    ahead.stop(Some(pick)).await;
    assert!(cancel.load(Ordering::SeqCst));
    assert!(ahead.taken_over.is_none());
    assert!(ahead.running.is_none());
}

#[tokio::test]
async fn repaired_mods_stop_the_plan_in_progress_and_it_is_made_again() {
    let mut ahead = Ahead::new();
    let pick = key(81_005);
    let cancel = warm(&mut ahead, pick, true);
    ahead.plan_again();
    assert!(cancel.load(Ordering::SeqCst));
    assert_eq!(ahead.follow(Some(pick), false, None).start, None);
    assert_eq!(
        ahead.tracker.finished(pick, true),
        Some(pick),
        "a plan of the old files does not count, even when it finished"
    );
}

#[tokio::test]
async fn another_map_stops_the_plan_made_under_the_old_rules() {
    let mut ahead = Ahead::new();
    let cancel = warm(&mut ahead, key(81_005), true);
    ahead.follow_map(Some(11));
    assert!(!cancel.load(Ordering::SeqCst), "same rules as no lobby");
    ahead.follow_map(Some(12));
    assert!(cancel.load(Ordering::SeqCst));
}

#[test]
fn the_pick_planned_ahead_is_the_one_the_arm_asks_for() {
    let mut state = picked(GamePhase::ChampSelect, None, 81_005);
    state.mods = custom(&[81]);
    let planned = predicted_picks(&state)[0].0;
    state.champion_id = Some(81);
    match wanted_skin_when(&state, true) {
        WantedSkin::Skin(wanted) => assert_eq!(planned, wanted),
        _ => panic!("the locked champion has a skin to arm"),
    }
}

#[test]
fn only_a_plan_made_while_idle_waits_for_the_client_to_finish_opening() {
    let secs = Duration::from_secs;
    assert_eq!(settle_left(WarmReason::Idle, secs(0)), secs(120));
    assert_eq!(settle_left(WarmReason::Idle, secs(100)), secs(20));
    assert_eq!(settle_left(WarmReason::Idle, secs(500)), secs(0));
    for reason in [
        WarmReason::Lobby,
        WarmReason::ChampSelect,
        WarmReason::Reconnect,
    ] {
        assert_eq!(settle_left(reason, secs(0)), secs(0));
    }
}

#[tokio::test]
async fn a_waiting_plan_starts_at_once_when_its_skin_is_picked() {
    let mut ahead = Ahead::new();
    let pick = key(81_005);
    let mut signals = None;
    ahead.launch(pick, |given| {
        signals = Some(given);
        Box::pin(std::future::pending())
    });
    let signals = signals.expect("the warm-up got its signals");
    let day = Duration::from_secs(86_400);
    let past_debounce = WARM_DEBOUNCE + Duration::from_millis(400);

    ahead.hurry(Some((pick, WarmReason::Idle)));
    ahead.hurry(Some((key(81_009), WarmReason::ChampSelect)));
    let waited = tokio::time::timeout(past_debounce, signals.wait(day)).await;
    assert!(waited.is_err(), "an idle plan keeps waiting");

    ahead.hurry(Some((pick, WarmReason::ChampSelect)));
    let waited = tokio::time::timeout(Duration::from_secs(30), signals.wait(day)).await;
    assert_eq!(waited, Ok(true));

    ahead.cancel_running();
    assert!(!signals.wait(day).await);
}

#[test]
fn a_skin_planned_while_unselected_is_prepared_in_full_once_it_is_selected() {
    let mut tracker = WarmTracker::default();
    let skin = key(81_005);
    let spare = [(skin, WarmReason::Spare)];
    let selected = [(skin, WarmReason::Idle)];
    assert_eq!(tracker.observe(Some(skin), false).start, Some(skin));
    assert_eq!(tracker.finished_spare(skin, true), None);
    assert_eq!(tracker.next_of(&spare), None, "a spare plan is made once");
    assert_eq!(tracker.next_of(&selected), Some(selected[0]));
    assert_eq!(tracker.observe(Some(skin), false).start, Some(skin));
    assert_eq!(tracker.finished(skin, true), None);
    assert!(!tracker.stop());
    assert_eq!(tracker.next_of(&selected), None, "an arm does not redo it");
    assert_eq!(tracker.next_of(&spare), None);
}
