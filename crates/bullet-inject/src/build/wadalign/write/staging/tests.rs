use super::index::{INDEX_VERSION, SOURCES_DIR_NAME, StagingIndex, StagingRecord, save_index};
use super::*;
use std::collections::BTreeMap;

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "bullet-pristine-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0); // ignore-ok: test fixture cleanup
    }
}

fn slot(offset: u64, patched: &[u8], original: &[u8]) -> SlotPatch {
    SlotPatch {
        data_offset: offset,
        checksum: 0,
        chunk: patched.to_vec(),
        original: original.to_vec(),
        lead: Vec::new(),
        tail: Vec::new(),
    }
}

#[test]
fn the_relative_key_survives_a_round_trip_through_the_cache_path() {
    let game_dir = Path::new("X:").join("Riot").join("Game");
    let wad = game_dir.join("DATA").join("FINAL").join("Map11.wad.client");
    let key = rel_key(&game_dir, &wad);
    assert_eq!(key, "DATA/FINAL/Map11.wad.client");
    let root = Path::new("X:").join("_bullet_sources");
    assert_eq!(
        source_path(&root, &key),
        root.join("DATA").join("FINAL").join("Map11.wad.client")
    );
}

#[test]
fn a_relative_wad_path_is_used_as_the_key_unchanged() {
    let key = rel_key(
        Path::new("X:/Riot/Game"),
        Path::new("DATA/Global.wad.client"),
    );
    assert_eq!(key, "DATA/Global.wad.client");
}

#[cfg(windows)]
#[test]
fn the_cache_sits_on_the_game_volume_and_outside_the_game_folder() {
    let game_dir = PathBuf::from("X:\\Riot Games\\League\\Game");
    let root = staging_root(&game_dir).expect("cache root");
    assert!(!root.starts_with(&game_dir));
    assert_eq!(root, PathBuf::from("X:\\").join(SOURCES_DIR_NAME));
    assert!(staging_root(Path::new("Game/DATA")).is_none());
}

#[test]
fn the_index_round_trips_and_a_foreign_version_is_discarded() {
    let dir = TempDir::new("index");
    let mut index = StagingIndex {
        version: INDEX_VERSION,
        entries: BTreeMap::new(),
    };
    index.entries.insert(
        "DATA/Global.wad.client".to_owned(),
        StagingRecord {
            size: 42,
            header_checksum: 7,
            patched: Vec::new(),
        },
    );
    save_index(&dir.0, &index, false);
    let loaded = load_index(&dir.0);
    assert_eq!(loaded.entries, index.entries);

    index.version = INDEX_VERSION + 1;
    save_index(&dir.0, &index, false);
    assert!(load_index(&dir.0).entries.is_empty());
}

#[test]
fn a_missing_index_record_keeps_the_copy_out_of_the_hot_swap() {
    let dir = TempDir::new("missing");
    let wad = dir.0.join("Global.wad.client");
    std::fs::write(&wad, vec![0u8; 4096]).unwrap();
    let index = StagingIndex::default();
    assert!(!entry_matches(&index, "Global.wad.client", &wad, &wad));
}

#[test]
fn patching_a_copy_and_reverting_it_restores_every_original_byte() {
    let dir = TempDir::new("revert");
    let original: Vec<u8> = (0..4096u32).map(|i| (i % 251) as u8).collect();
    let source = dir.0.join("source.wad.client");
    let copy = dir.0.join("copy.wad.client");
    std::fs::write(&source, &original).unwrap();
    std::fs::write(&copy, &original).unwrap();

    let slots = vec![
        slot(1024, &[0xAA; 16], &original[1024..1040]),
        slot(2048, &[0xBB; 32], &original[2048..2080]),
    ];
    write_slots_to_source(&copy, &slots, &source).unwrap();

    let patched = std::fs::read(&copy).unwrap();
    assert_eq!(patched.len(), original.len());
    assert_eq!(&patched[1024..1040], &[0xAA; 16]);
    assert_eq!(&patched[2048..2080], &[0xBB; 32]);
    assert_ne!(patched, original);

    assert!(clear_slots_in_source(&copy, &slots));
    assert_eq!(std::fs::read(&copy).unwrap(), original);
}

#[test]
fn a_game_folder_without_a_volume_root_offers_no_source_so_the_skin_is_refused() {
    let game_dir = Path::new("Game");
    let patch = WadAlignPatch {
        key: 0x2002,
        wads: std::collections::HashMap::from([(
            PathBuf::from("DATA/Global.wad.client"),
            vec![slot(1024, &[0xCC; 8], &[7u8; 8])],
        )]),
    };
    assert!(staging_root(game_dir).is_none());
    assert!(
        prepare_sources(game_dir, &patch, &|| false)
            .expect("prepare")
            .is_empty()
    );
}

fn staged(dir: &Path, bytes: &[u8]) -> (PathBuf, PathBuf, PathBuf, StagingIndex) {
    let root = dir.join("root");
    let game = dir.join("game");
    std::fs::create_dir_all(&game).unwrap();
    let wad = game.join("Global.wad.client");
    std::fs::write(&wad, bytes).unwrap();
    let cached = source_path(&root, "Global.wad.client");
    let mut index = StagingIndex::default();
    assert!(super::copy::stage_one(
        &mut index,
        "Global.wad.client",
        &wad,
        &cached,
        &|| false
    ));
    save_index(&root, &index, false);
    (root, wad, cached, index)
}

fn patched_ranges(root: &Path) -> usize {
    load_index(root)
        .entries
        .get("Global.wad.client")
        .unwrap()
        .patched
        .len()
}

#[test]
fn a_copy_left_patched_by_a_crashed_session_is_repaired_from_the_game_file() {
    let dir = TempDir::new("repair");
    let original: Vec<u8> = (0..8192u32).map(|i| (i % 251) as u8).collect();
    let (root, wad, cached, mut index) = staged(&dir.0, &original);

    let slots = vec![slot(1024, &[0xAA; 16], &original[1024..1040])];
    mark_patched(&mut index, "Global.wad.client", &slots);
    assert!(save_index(&root, &index, true));
    write_slots_to_source(&cached, &slots, &wad).unwrap();
    assert_ne!(std::fs::read(&cached).unwrap(), original);

    let mut next = load_index(&root);
    assert_eq!(patched_ranges(&root), 1);
    assert!(!entry_matches(&next, "Global.wad.client", &wad, &cached));

    assert!(repair_entry(
        &root,
        &mut next,
        "Global.wad.client",
        &wad,
        &cached,
        false
    ));
    assert_eq!(std::fs::read(&cached).unwrap(), original);
    assert!(entry_matches(&next, "Global.wad.client", &wad, &cached));
    assert_eq!(patched_ranges(&root), 1);

    assert!(!repair_entry(
        &root,
        &mut next,
        "Global.wad.client",
        &wad,
        &cached,
        true
    ));
    assert_eq!(patched_ranges(&root), 0);
}

#[test]
fn a_stale_patch_the_next_match_never_touches_is_put_back_before_it_is_used() {
    let dir = TempDir::new("stale");
    let original: Vec<u8> = (0..8192u32).map(|i| (i % 241) as u8).collect();
    let (root, wad, cached, mut index) = staged(&dir.0, &original);

    let first = vec![slot(1024, &[0xAA; 16], &original[1024..1040])];
    mark_patched(&mut index, "Global.wad.client", &first);
    assert!(save_index(&root, &index, true));
    write_slots_to_source(&cached, &first, &wad).unwrap();

    let second = vec![slot(4096, &[0xBB; 32], &original[4096..4128])];
    let mut next = load_index(&root);
    assert!(repair_entry(
        &root,
        &mut next,
        "Global.wad.client",
        &wad,
        &cached,
        false
    ));
    mark_patched(&mut next, "Global.wad.client", &second);
    write_slots_to_source(&cached, &second, &wad).unwrap();

    let patched = std::fs::read(&cached).unwrap();
    assert_eq!(&patched[1024..1040], &original[1024..1040]);
    assert_eq!(&patched[4096..4128], &[0xBB; 32]);
    assert_eq!(next.entries["Global.wad.client"].patched.len(), 2);
}

#[test]
fn a_copy_this_session_cleaned_is_reused_and_its_record_waits_for_the_flush() {
    let dir = TempDir::new("reset");
    let original: Vec<u8> = (0..8192u32).map(|i| (i % 239) as u8).collect();
    let (root, wad, cached, mut index) = staged(&dir.0, &original);

    let slots = vec![slot(2048, &[0xCC; 8], &original[2048..2056])];
    mark_patched(&mut index, "Global.wad.client", &slots);
    assert!(save_index(&root, &index, true));
    write_slots_to_source(&cached, &slots, &wad).unwrap();
    assert!(!entry_matches(&index, "Global.wad.client", &wad, &cached));

    assert!(clear_slots_in_source(&cached, &slots));
    note_clean(&cached);
    assert_eq!(std::fs::read(&cached).unwrap(), original);
    assert!(entry_matches(&index, "Global.wad.client", &wad, &cached));
    assert_eq!(patched_ranges(&root), 1);

    forget_clean(&cached);
    assert!(!entry_matches(&index, "Global.wad.client", &wad, &cached));
}

#[test]
fn slots_are_written_as_whole_pages_taken_from_the_game_file() {
    let dir = TempDir::new("pages");
    let original: Vec<u8> = (0..10_000u32).map(|i| (i % 233) as u8).collect();
    let source = dir.0.join("source.wad.client");
    let copy = dir.0.join("copy.wad.client");
    std::fs::write(&source, &original).unwrap();
    let mut dirty = original.clone();
    dirty[200] ^= 0xFF;
    dirty[5000] ^= 0xFF;
    dirty[9000] ^= 0xFF;
    std::fs::write(&copy, &dirty).unwrap();

    let slots = vec![
        slot(9_990, &[0xCC; 10], &original[9_990..10_000]),
        slot(100, &[0xAA; 50], &original[100..150]),
        slot(300, &[0xBB; 20], &original[300..320]),
    ];
    write_slots_to_source(&copy, &slots, &source).unwrap();

    let mut expected = original.clone();
    expected[100..150].fill(0xAA);
    expected[300..320].fill(0xBB);
    expected[9_990..10_000].fill(0xCC);
    expected[5000] ^= 0xFF;
    assert_eq!(std::fs::read(&copy).unwrap(), expected);
}

#[test]
fn a_slot_past_the_end_of_the_copy_is_refused_and_the_copy_keeps_its_size() {
    let dir = TempDir::new("past");
    let original = vec![7u8; 6000];
    let source = dir.0.join("source.wad.client");
    let copy = dir.0.join("copy.wad.client");
    std::fs::write(&source, &original).unwrap();
    std::fs::write(&copy, &original).unwrap();

    let slots = vec![slot(5_990, &[0xAA; 20], &[7u8; 20])];
    assert!(write_slots_to_source(&copy, &slots, &source).is_err());
    assert_eq!(std::fs::read(&copy).unwrap(), original);
}

#[test]
fn staging_ahead_copies_what_is_missing_and_leaves_a_patched_copy_alone() {
    let dir = TempDir::new("ahead");
    let original: Vec<u8> = (0..8192u32).map(|i| (i % 229) as u8).collect();
    let (root, wad, cached, mut index) = staged(&dir.0, &original);
    let game = wad.parent().unwrap().to_path_buf();
    let champion = game.join("Champion.wad.client");
    std::fs::write(&champion, vec![3u8; 5000]).unwrap();

    let slots = vec![slot(1024, &[0xAA; 16], &original[1024..1040])];
    mark_patched(&mut index, "Global.wad.client", &slots);
    assert!(save_index(&root, &index, true));
    write_slots_to_source(&cached, &slots, &wad).unwrap();
    let patched = std::fs::read(&cached).unwrap();

    let wads = vec![wad.clone(), champion.clone()];
    let ahead = super::copy::stage(&game, &root, &wads, false, &|| false);
    assert_eq!((ahead.copied, ahead.repaired), (1, 0));
    assert_eq!(
        std::fs::read(source_path(&root, "Champion.wad.client")).unwrap(),
        vec![3u8; 5000]
    );
    assert_eq!(std::fs::read(&cached).unwrap(), patched);
    assert_eq!(patched_ranges(&root), 1);

    let again = super::copy::stage(&game, &root, &wads, false, &|| false);
    assert_eq!((again.copied, again.repaired), (0, 0));

    let settled = super::copy::stage(&game, &root, &wads, true, &|| false);
    assert_eq!((settled.copied, settled.repaired), (0, 1));
    assert_eq!(std::fs::read(&cached).unwrap(), original);
    assert_eq!(patched_ranges(&root), 0);
}

#[test]
fn a_stopped_copy_leaves_no_prepared_file_and_no_record() {
    let dir = TempDir::new("stopped");
    let (root, game) = (dir.0.join("root"), dir.0.join("game"));
    std::fs::create_dir_all(&game).unwrap();
    let wads = vec![game.join("A.wad.client"), game.join("B.wad.client")];
    for wad in &wads {
        std::fs::write(wad, vec![5u8; 9000]).unwrap();
    }
    let asked = std::cell::Cell::new(0u32);
    let stopped = super::copy::stage(&game, &root, &wads, false, &|| {
        asked.set(asked.get() + 1);
        asked.get() > 2
    });
    assert_eq!(stopped.copied, 0);
    assert!(load_index(&root).entries.is_empty());
    assert!(!source_path(&root, "A.wad.client").exists());
    assert!(!source_path(&root, "B.wad.client").exists());

    let whole = super::copy::stage(&game, &root, &wads, false, &|| false);
    assert_eq!(whole.copied, 2);
    assert_eq!(load_index(&root).entries.len(), 2);
}

#[test]
fn reverting_a_copy_that_is_not_there_reports_failure() {
    let dir = TempDir::new("absent");
    assert!(!clear_slots_in_source(
        &dir.0.join("gone.wad.client"),
        &[slot(0, &[1], &[0])]
    ));
}

#[test]
fn an_abandoned_arm_leaves_copies_that_were_already_prepared_untouched() {
    let dir = TempDir::new("latestop");
    let original: Vec<u8> = (0..8192u32).map(|i| (i % 251) as u8).collect();
    let (root, wad, cached, _) = staged(&dir.0, &original);
    let game = wad.parent().unwrap();
    let patch = WadAlignPatch {
        key: 1,
        wads: std::iter::once((
            wad.clone(),
            vec![slot(1024, &[0xAA; 16], &original[1024..1040])],
        ))
        .collect(),
    };
    let stopped = prepare_under(&root, game, &patch, &|| true).unwrap();
    assert!(stopped.is_empty());
    assert_eq!(std::fs::read(&cached).unwrap(), original);
    let prepared = prepare_under(&root, game, &patch, &|| false).unwrap();
    assert_eq!(prepared, [(wad.clone(), cached.clone())]);
    assert_ne!(std::fs::read(&cached).unwrap(), original);
}
