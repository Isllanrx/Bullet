use super::arm_key::{WantedSkin, lobby_arm_key, lobby_overlay_serves};
use super::*;
use super::{champ_select_state, target};

fn swiftplay_state(
    phase: bullet_core::phase::GamePhase,
    targets: Vec<bullet_core::overlay::OverlayTarget>,
) -> bullet_core::state::AppState {
    let slot = |champion_id: u32| bullet_core::lobby::LobbySlot {
        champion_id,
        skin_id: champion_id * 1000,
    };
    bullet_core::state::AppState {
        phase,
        champion_id: Some(238),
        lobby: Some(bullet_core::lobby::LobbyPicks {
            slots: vec![slot(238), slot(103)],
            targets,
        }),
        ..Default::default()
    }
}

#[test]
fn a_swiftplay_lobby_arms_one_patcher_for_both_champions() {
    use bullet_core::phase::GamePhase;
    let state = swiftplay_state(
        GamePhase::Matchmaking,
        vec![target(103, 103_015), target(238, 238_012)],
    );
    assert!(arms_in_lobby(&state));
    let WantedSkin::Skin(key) = wanted_skin(&state) else {
        panic!("both lobby skins must be armed");
    };
    assert!(key.lobby);
    assert_eq!(
        (key.champ_id, key.entry_id, key.second),
        (238, Some(238_012), Some((103, 103_015))),
        "slot order, not the order the skins were picked in"
    );
    assert!(key.covers(238) && key.covers(103) && !key.covers(1));
    assert_eq!(lobby_arm_key(&state), Some(key));
}

#[test]
fn a_lobby_with_base_skins_only_arms_nothing_and_the_match_itself_is_not_lobby_arming() {
    use bullet_core::phase::GamePhase;
    let base = swiftplay_state(GamePhase::Lobby, vec![target(238, 238_000)]);
    assert_eq!(wanted_skin(&base), WantedSkin::Nothing);

    let one = swiftplay_state(GamePhase::Lobby, vec![target(103, 103_015)]);
    let WantedSkin::Skin(key) = wanted_skin(&one) else {
        panic!("one lobby skin is enough to arm");
    };
    assert_eq!((key.champ_id, key.second), (103, None));

    assert!(!arms_in_lobby(&swiftplay_state(
        GamePhase::InProgress,
        Vec::new()
    )));
    assert!(!arms_in_lobby(&champ_select_state(Some(238), None)));
}

#[test]
fn a_lobby_left_over_in_champion_select_never_replaces_the_locked_champion() {
    use bullet_core::phase::GamePhase;
    let mut state = swiftplay_state(GamePhase::ChampSelect, vec![target(238, 238_012)]);
    state.champion_id = Some(84);
    state.overlay_target = Some(target(84, 84_009));
    let WantedSkin::Skin(key) = wanted_skin(&state) else {
        panic!("the champion select pick must be armed");
    };
    assert_eq!(
        (key.champ_id, key.entry_id, key.lobby),
        (84, Some(84_009), false)
    );
}

#[test]
fn the_champion_select_of_a_lobby_pick_mode_keeps_the_patcher_armed_in_the_lobby() {
    use bullet_core::phase::GamePhase;
    let lobby = swiftplay_state(GamePhase::ReadyCheck, vec![target(238, 238_012)]);
    let WantedSkin::Skin(armed) = wanted_skin(&lobby) else {
        panic!("the lobby skin must be armed");
    };

    let mut select = swiftplay_state(GamePhase::ChampSelect, vec![target(238, 238_012)]);
    select.overlay_target = Some(target(238, 238_012));
    let wanted = wanted_skin(&select);
    assert_eq!(wanted, WantedSkin::Skin(armed));
    assert!(!should_disarm(wanted, armed));
    assert!(matches!(
        arm_decision(wanted, Some(armed)),
        ArmDecision::Settled
    ));

    select.overlay_target = Some(target(238, 238_013));
    let WantedSkin::Skin(changed) = wanted_skin(&select) else {
        panic!("a skin changed in champion select must be armed");
    };
    assert_eq!((changed.entry_id, changed.lobby), (Some(238_013), false));
    assert!(should_disarm(WantedSkin::Skin(changed), armed));
}

#[test]
fn the_match_giving_the_second_lobby_champion_keeps_the_patcher_armed_for_both() {
    use bullet_core::phase::GamePhase;
    let picks = vec![target(238, 238_012), target(103, 103_015)];
    let lobby = swiftplay_state(GamePhase::ReadyCheck, picks.clone());
    let WantedSkin::Skin(armed) = wanted_skin(&lobby) else {
        panic!("both lobby skins must be armed");
    };

    let mut select = swiftplay_state(GamePhase::ChampSelect, picks);
    select.champion_id = Some(103);
    select.overlay_target = Some(target(238, 238_012));
    assert_eq!(wanted_skin(&select), WantedSkin::Skin(armed));

    select.overlay_target = Some(target(103, 103_000));
    assert!(should_disarm(wanted_skin(&select), armed));
}

#[test]
fn a_lobby_key_knows_each_champions_skin_and_the_other_champions_mods() {
    use bullet_core::phase::GamePhase;
    let state = swiftplay_state(
        GamePhase::Lobby,
        vec![target(238, 238_012), target(103, 103_015)],
    );
    let key = lobby_arm_key(&state).expect("lobby key");
    assert_eq!(key.entry_for(238), Some(238_012));
    assert_eq!(key.entry_for(103), Some(103_015));
    assert_eq!(key.entry_for(1), None);
    assert_eq!(key.picks(), vec![(238, 238_012), (103, 103_015)]);

    let mut only_mods = swiftplay_state(GamePhase::Lobby, Vec::new());
    assert_eq!(lobby_arm_key(&only_mods), None);
    only_mods
        .mods
        .skin
        .insert(103, "bullet:skin/ahri-custom".into());
    let key = lobby_arm_key(&only_mods).expect("a custom skin of the second champion arms too");
    assert_eq!((key.entry_id, key.lobby), (None, true));
    assert_ne!(key.mods, 0);
}

#[test]
fn turning_injection_off_disarms_every_pick_and_schedules_nothing() {
    use bullet_core::phase::GamePhase;
    let champ_select = champ_select_state(Some(81), Some(target(81, 81065)));
    let lobby = swiftplay_state(
        GamePhase::Matchmaking,
        vec![target(103, 103_015), target(238, 238_012)],
    );
    for state in [&champ_select, &lobby] {
        let WantedSkin::Skin(armed) = wanted_skin_when(state, true) else {
            panic!("with injection on the pick must be wanted");
        };
        assert_eq!(wanted_skin_when(state, true), wanted_skin(state));

        let off = wanted_skin_when(state, false);
        assert_eq!(off, WantedSkin::Nothing);
        assert!(
            should_disarm(off, armed),
            "an armed patcher must be stopped"
        );
        assert!(matches!(arm_decision(off, None), ArmDecision::Settled));
        assert!(matches!(
            arm_decision(off, Some(armed)),
            ArmDecision::Settled
        ));
    }
}

#[test]
fn a_lobby_overlay_with_a_map_mod_serves_whichever_lobby_champion_the_match_gives() {
    use bullet_core::phase::GamePhase;
    let mut state = swiftplay_state(GamePhase::Matchmaking, vec![target(238, 238_012)]);
    state.mods = bullet_core::mods::ModSelection {
        map: Some("bullet:maps/Winter".into()),
        ..Default::default()
    };
    let WantedSkin::Skin(key) = wanted_skin(&state) else {
        panic!("a lobby skin with a map mod must arm");
    };
    let lobby = state.lobby.as_ref();
    assert!(!key.covers(103));
    assert!(lobby_overlay_serves(&key, lobby, &state.mods, 103));
    assert!(lobby_overlay_serves(&key, lobby, &state.mods, 238));
    assert!(!lobby_overlay_serves(&key, lobby, &state.mods, 1));

    let without_mods = bullet_core::mods::ModSelection::default();
    let skin_only = swiftplay_state(GamePhase::Matchmaking, vec![target(238, 238_012)]);
    let WantedSkin::Skin(skin_key) = wanted_skin(&skin_only) else {
        panic!("one lobby skin must arm");
    };
    assert!(!lobby_overlay_serves(
        &skin_key,
        skin_only.lobby.as_ref(),
        &without_mods,
        103
    ));

    assert!(!lobby_overlay_serves(&key, None, &state.mods, 103));
    assert!(lobby_overlay_serves(&key, None, &state.mods, 238));
    assert!(
        !lobby_overlay_serves(&key, lobby, &without_mods, 103),
        "mods cleared after arming no longer serve another lobby champion"
    );
}

#[test]
fn a_tft_lobby_arms_tft_loadout_without_champ_select() {
    use bullet_core::phase::GamePhase;
    use bullet_core::state::QueueInfo;
    use bullet_core::tft::{TftLoadout, TftSwap};

    let state = bullet_core::state::AppState {
        phase: GamePhase::Lobby,
        queue: Some(QueueInfo {
            queue_id: 1090,
            map_id: 22,
            game_mode: "TFT".into(),
        }),
        tft_loadout: TftLoadout {
            tactician: Some(TftSwap {
                donor_id: 1,
                donor_path: "data/characters/petpenguknight/skins/skin1.bin".into(),
                target_id: 12,
                target_path: "data/characters/petpenguknight/skins/skin12.bin".into(),
                name: "Pengu Knight".into(),
            }),
            ..Default::default()
        },
        ..Default::default()
    };

    assert!(arms_in_lobby(&state));
    let WantedSkin::Skin(key) = wanted_skin(&state) else {
        panic!("TFT lobby with loadout must arm without ChampSelect");
    };
    assert!(key.lobby);
    assert_ne!(key.tft, 0);
    assert_eq!(key.champ_id, 0);
    assert_eq!(key.entry_id, None);
    assert!(key.serves_tft(state.queue.as_ref()));
}

#[test]
fn a_tft_arm_serves_only_a_tft_match_and_only_with_cosmetics() {
    use bullet_core::state::QueueInfo;

    let tft_queue = QueueInfo {
        queue_id: 1090,
        map_id: 22,
        game_mode: "TFT".into(),
    };
    let rift_queue = QueueInfo {
        queue_id: 420,
        map_id: 11,
        game_mode: "CLASSIC".into(),
    };
    let key = ArmKey {
        champ_id: 0,
        entry_id: None,
        mods: 0,
        classic_slot: None,
        party: 0,
        second: None,
        lobby: true,
        tft: 7,
    };
    assert!(key.serves_tft(Some(&tft_queue)));
    assert!(!key.serves_tft(Some(&rift_queue)));
    assert!(!key.serves_tft(None));
    assert!(!ArmKey { tft: 0, ..key }.serves_tft(Some(&tft_queue)));
}

#[test]
fn the_reconnect_screen_keeps_nothing_armed_without_a_running_patcher() {
    let state = champ_select_state(Some(238), Some(target(238, 238_001)));
    for wanted in [
        WantedSkin::Unknown,
        WantedSkin::Nothing,
        wanted_skin(&state),
    ] {
        let (armed, running) = resume_for_reconnect(None, wanted, 0);
        assert!(armed.is_none() && running.is_none());
    }
}

#[test]
fn a_repeated_log_key_is_reported_only_when_it_changes() {
    let slot = std::sync::Mutex::new(None);
    assert!(changed_since_last(&slot, "LtkStandalone|D:/Game".into()));
    assert!(!changed_since_last(&slot, "LtkStandalone|D:/Game".into()));
    assert!(changed_since_last(&slot, "OnDisk|D:/Game".into()));
    assert!(changed_since_last(&slot, "LtkStandalone|D:/Game".into()));
}
