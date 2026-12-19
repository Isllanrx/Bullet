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
    save_index(&dir.0, &index);
    let loaded = load_index(&dir.0);
    assert_eq!(loaded.entries, index.entries);

    index.version = INDEX_VERSION + 1;
    save_index(&dir.0, &index);
    assert!(load_index(&dir.0).entries.is_empty());
}

#[test]
fn a_missing_index_record_keeps_the_copy_out_of_the_hot_swap() {
    let dir = TempDir::new("missing");
    let wad = dir.0.join("Global.wad.client");
    std::fs::write(&wad, vec![0u8; 4096]).unwrap();
    let index = StagingIndex::default();
    assert!(!entry_matches(
        &index,
        "Global.wad.client",
        &wad,
        &wad,
        &[slot(0, &[1], &[0])]
    ));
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
        prepare_sources(game_dir, &patch)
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
        &cached
    ));
    save_index(&root, &index);
    (root, wad, cached, index)
}

#[test]
fn a_copy_left_patched_by_a_crashed_session_is_repaired_from_the_game_file() {
    let dir = TempDir::new("repair");
    let original: Vec<u8> = (0..8192u32).map(|i| (i % 251) as u8).collect();
    let (root, wad, cached, mut index) = staged(&dir.0, &original);

    let slots = vec![slot(1024, &[0xAA; 16], &original[1024..1040])];
    mark_patched(&root, &mut index, "Global.wad.client", &slots);
    write_slots_to_source(&cached, &slots, &wad).unwrap();
    assert_ne!(std::fs::read(&cached).unwrap(), original);

    let mut next = load_index(&root);
    assert_eq!(
        next.entries.get("Global.wad.client").unwrap().patched.len(),
        1
    );
    assert!(!entry_matches(
        &next,
        "Global.wad.client",
        &wad,
        &cached,
        &slots
    ));

    repair_entry(&root, &mut next, "Global.wad.client", &wad, &cached);
    assert_eq!(std::fs::read(&cached).unwrap(), original);
    assert!(entry_matches(
        &next,
        "Global.wad.client",
        &wad,
        &cached,
        &slots
    ));
    assert!(
        load_index(&root)
            .entries
            .get("Global.wad.client")
            .unwrap()
            .patched
            .is_empty()
    );
}

#[test]
fn a_stale_patch_the_next_match_never_touches_is_put_back_before_it_is_used() {
    let dir = TempDir::new("stale");
    let original: Vec<u8> = (0..8192u32).map(|i| (i % 241) as u8).collect();
    let (root, wad, cached, mut index) = staged(&dir.0, &original);

    let first = vec![slot(1024, &[0xAA; 16], &original[1024..1040])];
    mark_patched(&root, &mut index, "Global.wad.client", &first);
    write_slots_to_source(&cached, &first, &wad).unwrap();

    let second = vec![slot(4096, &[0xBB; 32], &original[4096..4128])];
    let mut next = load_index(&root);
    repair_entry(&root, &mut next, "Global.wad.client", &wad, &cached);
    mark_patched(&root, &mut next, "Global.wad.client", &second);
    write_slots_to_source(&cached, &second, &wad).unwrap();

    let patched = std::fs::read(&cached).unwrap();
    assert_eq!(&patched[1024..1040], &original[1024..1040]);
    assert_eq!(&patched[4096..4128], &[0xBB; 32]);
}

#[test]
fn a_clean_reset_clears_the_record_so_the_next_match_reuses_the_copy() {
    let dir = TempDir::new("reset");
    let original: Vec<u8> = (0..8192u32).map(|i| (i % 239) as u8).collect();
    let (root, wad, cached, mut index) = staged(&dir.0, &original);

    let slots = vec![slot(2048, &[0xCC; 8], &original[2048..2056])];
    mark_patched(&root, &mut index, "Global.wad.client", &slots);
    write_slots_to_source(&cached, &slots, &wad).unwrap();
    assert!(clear_slots_in_source(&cached, &slots));
    clear_patched(&root, &mut index, "Global.wad.client");

    let next = load_index(&root);
    assert!(
        next.entries
            .get("Global.wad.client")
            .unwrap()
            .patched
            .is_empty()
    );
    assert!(entry_matches(
        &next,
        "Global.wad.client",
        &wad,
        &cached,
        &slots
    ));
    assert_eq!(std::fs::read(&cached).unwrap(), original);
}

#[test]
fn reverting_a_copy_that_is_not_there_reports_failure() {
    let dir = TempDir::new("absent");
    assert!(!clear_slots_in_source(
        &dir.0.join("gone.wad.client"),
        &[slot(0, &[1], &[0])]
    ));
}
