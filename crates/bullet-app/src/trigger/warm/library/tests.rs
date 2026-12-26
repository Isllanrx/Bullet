use super::*;
use bullet_core::mods::{ModCategory, ModPackage, ModSource};

fn installed_mod(id: &str, skin: bool, bytes: u64) -> LibraryMod {
    LibraryMod {
        id: id.to_owned(),
        skin,
        bytes,
        stamp: 0,
    }
}

fn ids(plans: &[(ArmKey, ModSelection)]) -> Vec<String> {
    plans
        .iter()
        .flat_map(|(key, selection)| {
            selection
                .ordered_ids(Some(key.champ_id))
                .into_iter()
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .collect()
}

#[test]
fn every_installed_mod_that_is_not_selected_gets_its_own_plan() {
    let mods = [
        installed_mod("bullet:maps/Rift", false, 10),
        installed_mod("bullet:maps/Old", false, 10),
        installed_mod("bullet:skins/itachi", true, 10),
        installed_mod("bullet:skins/238/shadow", true, 10),
    ];
    let mut selected = ModSelection {
        map: Some("bullet:maps/Rift".into()),
        ..ModSelection::default()
    };
    let plans = plans_of(&mods, &selected);
    assert_eq!(
        ids(&plans),
        [
            "bullet:maps/Old",
            "bullet:skins/itachi",
            "bullet:skins/238/shadow"
        ]
    );
    let champions: Vec<u32> = plans.iter().map(|(key, _)| key.champ_id).collect();
    assert_eq!(champions, [ANY_CHAMPION, ANY_CHAMPION, 238]);
    selected.skin.insert(238, "bullet:skins/itachi".into());
    assert_eq!(plans_of(&mods, &selected).len(), 2);
}

#[test]
fn a_large_library_is_planned_only_up_to_its_limits() {
    let many: Vec<LibraryMod> = (0..100)
        .map(|n| installed_mod(&format!("bullet:maps/{n}x"), false, 1))
        .collect();
    assert_eq!(plans_of(&many, &ModSelection::default()).len(), MOST_MODS);
    let large = [
        installed_mod("bullet:maps/huge", false, MOST_BYTES + 1),
        installed_mod("bullet:maps/small", false, 1),
    ];
    assert_eq!(
        ids(&plans_of(&large, &ModSelection::default())),
        ["bullet:maps/small"]
    );
}

#[test]
fn nothing_is_planned_ahead_once_champion_select_starts() {
    let mut library = Library {
        listed: Some((
            std::time::Instant::now(),
            vec![installed_mod("bullet:maps/Rift", false, 1)],
        )),
        ..Library::default()
    };
    let mut state = bullet_core::state::AppState {
        lcu_connected: true,
        phase: GamePhase::Lobby,
        ..Default::default()
    };
    let picks = library.picks(&[], &state);
    assert_eq!(picks.len(), 1);
    assert!(library.selection_of(picks[0].0).is_some());
    state.phase = GamePhase::ChampSelect;
    assert!(library.picks(&[], &state).is_empty());
}

#[test]
fn a_mod_installed_as_a_folder_weighs_what_its_files_weigh() {
    let root = std::env::temp_dir().join(format!("bullet_library_folder_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root); // ignore-ok: the fixture may not exist yet
    std::fs::create_dir_all(root.join("WAD").join("Zed.wad.client")).expect("folders");
    std::fs::write(
        root.join("WAD").join("Zed.wad.client").join("a"),
        [0u8; 700],
    )
    .expect("a");
    std::fs::write(root.join("WAD").join("b"), [0u8; 300]).expect("b");
    let weighed = content_of(&root).expect("content");
    assert_eq!(weighed.bytes, 1000);
    std::fs::write(root.join("WAD").join("b"), [0u8; 301]).expect("b");
    assert_ne!(content_of(&root).expect("content").stamp, weighed.stamp);
    let entry = ModEntry {
        id: "bullet:maps/folder".into(),
        name: "folder".into(),
        category: ModCategory::Map,
        source: ModSource::Bullet,
        path: root.clone(),
        package: ModPackage::Directory,
        description: None,
    };
    assert_eq!(LibraryMod::of(&entry, false).bytes, 1001);
    let _ = std::fs::remove_dir_all(&root); // ignore-ok: fixture cleanup
}

#[test]
fn a_library_that_changed_on_disk_is_reported_once() {
    let mut library = Library::default();
    library.relist(vec![installed_mod("bullet:maps/Rift", false, 1)]);
    assert!(!library.take_changed(), "the first listing is not a change");
    library.relist(vec![installed_mod("bullet:maps/Rift", false, 1)]);
    assert!(!library.take_changed());
    library.relist(vec![installed_mod("bullet:maps/Rift", false, 2)]);
    assert!(library.take_changed());
    assert!(!library.take_changed());
}
