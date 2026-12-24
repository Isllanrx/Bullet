use super::plan::predicted_picks;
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
