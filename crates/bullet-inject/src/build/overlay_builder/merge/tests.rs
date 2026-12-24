use super::super::tests::{TempDir, game, make_mod, write_wad};
use super::*;

fn zed_mod(mods: &Path) {
    let skin = make_mod(mods, "zed_skin");
    write_wad(
        &skin.join("WAD").join("Zed.wad.client"),
        &[
            (1, b"new skin0"),
            (3, b"new shadow"),
            (4, b"new particle"),
            (5, b"new cape"),
        ],
    );
}

fn planned(game: &Path, mods: &Path) -> Vec<(String, u64, Vec<u8>)> {
    let mut out: Vec<(String, u64, Vec<u8>)> =
        plan_entries(game, mods, &["zed_skin".into()], &AtomicBool::new(false))
            .expect("plan")
            .into_iter()
            .map(|e| {
                let wad = e
                    .wad_relpath
                    .file_name()
                    .expect("wad name")
                    .to_string_lossy()
                    .into_owned();
                (wad, e.path_hash, e.data)
            })
            .collect();
    out.sort();
    out
}

fn scramble_keeping_its_stamp(path: &Path) {
    let meta = std::fs::metadata(path).expect("meta");
    let modified = meta.modified().expect("mtime");
    let len = usize::try_from(meta.len()).expect("len");
    std::fs::write(path, vec![0xAAu8; len]).expect("scramble");
    std::fs::File::options()
        .write(true)
        .open(path)
        .expect("open")
        .set_modified(modified)
        .expect("stamp");
}

#[test]
fn an_on_disk_plan_lists_shared_entries_without_reading_the_other_game_wads() {
    let root = TempDir::new("entries_only");
    let game = game(&root.0);
    let mods = root.0.join("mods");
    zed_mod(&mods);

    let first = planned(&game, &mods);
    let listed: Vec<(&str, u64)> = first.iter().map(|(w, h, _)| (w.as_str(), *h)).collect();
    assert_eq!(
        listed,
        vec![
            ("Map11.wad.client", 3),
            ("Shadow.wad.client", 5),
            ("Zed.wad.client", 1),
            ("Zed.wad.client", 3),
            ("Zed.wad.client", 4),
            ("Zed.wad.client", 5),
        ],
        "the mod's entries, plus each one again for every game WAD that holds the same path"
    );

    let final_dir = game.join("DATA").join("FINAL");
    scramble_keeping_its_stamp(&final_dir.join("Champions").join("Shadow.wad.client"));
    scramble_keeping_its_stamp(
        &final_dir
            .join("Maps")
            .join("Shipping")
            .join("Map11.wad.client"),
    );

    assert_eq!(
        planned(&game, &mods),
        first,
        "a game WAD that only shares a path is never opened: its table of contents is not needed to list the entries"
    );
}

#[test]
fn a_cancelled_merge_stops_before_the_next_game_wad() {
    let root = TempDir::new("merge_cancel");
    let game_dir = game(&root.0);
    let mods = root.0.join("mods");
    zed_mod(&mods);
    let index = get_or_index_game(&game_dir).expect("index");
    let mod_index = index_mod(&mods.join("zed_skin"), "zed_skin").expect("mod");
    let mut overlay = BTreeMap::new();
    let mut mounts = MountRoles::default();

    let result = add_overlay_mod(
        &index,
        &mod_index,
        &mut overlay,
        &mut mounts,
        Merge::EntriesOnly,
        &AtomicBool::new(true),
    );

    assert!(matches!(result, Err(InjectError::Cancelled)));
    assert!(
        mounts.shared.is_empty(),
        "no other game WAD is visited once the plan was abandoned"
    );
}
