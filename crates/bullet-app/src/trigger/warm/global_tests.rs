use super::plan::{WarmReason, predicted_picks};
use super::tests::{custom, key, mods_key, picked};
use super::*;

const ANY: u32 = 0;

fn with_map(champions: &[u32]) -> bullet_core::mods::ModSelection {
    bullet_core::mods::ModSelection {
        map: Some("bullet:maps/Rift".into()),
        ..custom(champions)
    }
}

fn champions(state: &bullet_core::state::AppState) -> Vec<u32> {
    predicted_picks(state)
        .iter()
        .map(|(key, _)| key.champ_id)
        .collect()
}

fn trigger(name: &str) -> (PathBuf, InjectionTrigger) {
    let root = std::env::temp_dir().join(format!("bullet_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root); // ignore-ok: the fixture may not exist yet
    let data = root.join("Bullet");
    let mut paths = ResolvedPaths::discover_in(data.join("state"), data);
    paths.game_dir = root.join("Game");
    let (tx, rx) = bullet_core::state::new_state_channel();
    (root, InjectionTrigger::new(tx, rx, paths))
}

fn on_map(map_id: u32) -> Option<bullet_core::state::QueueInfo> {
    Some(bullet_core::state::QueueInfo {
        queue_id: 450,
        game_mode: "ARAM".into(),
        map_id,
    })
}

#[test]
fn the_global_mods_are_planned_alone_while_the_client_idles() {
    let mut state = picked(GamePhase::None, None, 81_005);
    state.mods = with_map(&[]);
    assert_eq!(
        predicted_picks(&state),
        [(mods_key(ANY, &state.mods), WarmReason::Idle)],
        "one plan serves every champion played with the base skin"
    );
    state.phase = GamePhase::Lobby;
    assert_eq!(champions(&state), [81, ANY]);
    state.overlay_target = None;
    assert_eq!(champions(&state), [ANY]);
    state.phase = GamePhase::Reconnect;
    assert!(predicted_picks(&state).is_empty());
}

#[test]
fn the_global_plan_comes_after_the_champion_on_screen_and_before_the_others() {
    let mut state = picked(GamePhase::None, None, 81_005);
    state.mods = with_map(&[7, 22, 81, 103, 238]);
    assert_eq!(champions(&state), [81, ANY, 7, 22, 103, 238]);
    state.mods = with_map(&[7, 22]);
    assert_eq!(champions(&state), [ANY, 7, 22]);
    let classic = 60_000 + 81;
    state.mods = with_map(&[7, classic]);
    state.overlay_target = Some(bullet_core::overlay::OverlayTarget {
        champion_id: classic,
        skin_id: classic * 1_000,
        chroma_id: None,
    });
    assert_eq!(champions(&state), [ANY, 7]);
}

#[test]
fn a_base_skin_pick_and_the_global_mods_are_one_plan() {
    let mut state = picked(GamePhase::ChampSelect, None, 81_000);
    state.mods = with_map(&[7]);
    assert_eq!(champions(&state), [81, 7]);
}

#[tokio::test]
async fn an_arm_for_a_champion_without_its_own_mod_lets_the_global_plan_finish() {
    let mods = with_map(&[7]);
    for (champ_id, kept) in [(81, true), (7, false)] {
        let mut ahead = Ahead::new();
        let globals = mods_key(ANY, &mods);
        ahead.tracker.observe(Some(globals), false);
        let flag = Arc::new(std::sync::Mutex::new(None));
        let seen = Arc::clone(&flag);
        ahead.launch(globals, move |signals| {
            signals.planning.store(true, Ordering::SeqCst);
            *seen.lock().expect("flag") = Some(signals.cancel);
            Box::pin(std::future::pending())
        });
        let cancel = flag.lock().expect("flag").take().expect("cancel flag");
        ahead.stop(Some(mods_key(champ_id, &mods))).await;
        assert!(ahead.running.is_none());
        assert_eq!(!cancel.load(Ordering::SeqCst), kept, "champion {champ_id}");
    }
}

#[tokio::test]
async fn plans_are_made_again_when_the_next_match_loads_a_map_with_other_rules() {
    let (root, trigger) = trigger("warm_map_rules");
    let mut state = picked(GamePhase::None, None, 81_005);
    state.mods = with_map(&[]);
    let globals = mods_key(ANY, &state.mods);
    let mut ahead = Ahead::new();
    let started = |ahead: &mut Ahead<'_>| {
        let started = ahead.running.take().map(|running| running.key);
        if let Some(key) = started {
            ahead.tracker.finished(key, true);
        }
        started
    };

    trigger.update_warm(&mut ahead, &state, false, None);
    assert_eq!(started(&mut ahead), Some(globals));
    trigger.update_warm(&mut ahead, &state, false, None);
    assert_eq!(started(&mut ahead), None, "planned once");
    state.queue = on_map(11);
    trigger.update_warm(&mut ahead, &state, false, None);
    assert_eq!(started(&mut ahead), None, "no queue means Summoner's Rift");
    state.queue = on_map(12);
    trigger.update_warm(&mut ahead, &state, false, None);
    assert_eq!(
        started(&mut ahead),
        Some(globals),
        "the plan of another map is another plan"
    );
    let _ = std::fs::remove_dir_all(&root); // ignore-ok: fixture cleanup
}

#[tokio::test]
async fn a_plan_running_under_the_rules_of_another_map_is_started_again() {
    let mut ahead = Ahead::new();
    let pick = key(81_005);
    assert_eq!(ahead.tracker.observe(Some(pick), false).start, Some(pick));
    ahead.launch(pick, |signals| {
        Box::pin(async move {
            signals.token.cancelled().await;
            WarmEnd::Skipped("fixture")
        })
    });
    ahead.follow_map(Some(12));
    assert_eq!(ahead.tracker.observe(Some(pick), false).start, None);
    let done = ahead.next_done().await;
    assert_eq!(
        ahead.tracker.finished(done.key, true),
        Some(pick),
        "a plan made under the old rules does not count"
    );
    ahead.follow_map(Some(12));
    assert_eq!(
        ahead.tracker.observe(Some(pick), false),
        Default::default(),
        "the same rules change nothing"
    );
}

#[cfg(not(feature = "ltk"))]
#[tokio::test]
async fn the_map_mod_is_not_unpacked_twice_when_the_idle_plan_already_does_it() {
    let (root, trigger) = trigger("map_prewarm");
    let mod_dir = trigger.paths.custom_mods_root.join("maps").join("Rift");
    std::fs::create_dir_all(mod_dir.join("META")).expect("meta");
    std::fs::create_dir_all(mod_dir.join("WAD")).expect("wad");
    std::fs::write(mod_dir.join("META").join("info.json"), "{}").expect("info");
    std::fs::write(mod_dir.join("WAD").join("Map11.wad.client"), b"RW").expect("wad");
    let slot = support::MapPrewarmSlot::default();
    let mut helpers = bullet_core::supervisor::Supervisor::new(CancellationToken::new());
    trigger.spawn_map_prewarm(&with_map(&[]), 1, &slot, &mut helpers);
    helpers.shutdown().await;
    let staged = std::fs::read_dir(&trigger.paths.mods_dir).map_or(0, Iterator::count);
    let _ = std::fs::remove_dir_all(&root); // ignore-ok: fixture cleanup
    assert_eq!(staged, 0);
}
