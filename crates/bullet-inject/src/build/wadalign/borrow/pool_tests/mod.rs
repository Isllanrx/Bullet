use super::*;
use crate::build::wadalign::borrow::{UNLOADED_DONOR_PATHS, unloaded_donors, unloaded_donors_for};
use crate::build::wadalign::host_index::HostSlot;

fn spec(csz: usize, usz: usize, kind: CompressionType) -> SlotSpec {
    SlotSpec {
        csz,
        usz,
        checksum: 0,
        kind,
    }
}

fn host(path_hash: u64, shared: bool, spec: SlotSpec) -> HostSlot {
    HostSlot {
        wad_path: PathBuf::from("Global.wad.client"),
        path_hash,
        data_offset: path_hash,
        spec,
        shared,
    }
}

fn allow(hashes: &[u64]) -> HashMap<u64, String> {
    hashes
        .iter()
        .map(|h| (*h, format!("data/donor_{h}.tex")))
        .collect()
}

fn index(slots: Vec<HostSlot>) -> HostIndex {
    let mut index = HostIndex::new();
    index.insert("Global".to_string(), slots);
    index
}

fn game_dir() -> std::path::PathBuf {
    let base = std::env::var("BULLET_GAME_DIR").expect("set BULLET_GAME_DIR");
    let p = std::path::PathBuf::from(base);
    if p.join("Game").is_dir() {
        p.join("Game")
    } else {
        p
    }
}

#[test]
fn a_place_reserved_for_a_data_file_is_never_a_mesh() {
    let zstd = |usz| spec(20_000, usz, CompressionType::Zstd);
    let hosts = index(vec![
        host(1, false, zstd(40_000)),
        host(2, false, zstd(50_000)),
    ]);
    let donors = HashMap::from([
        (1, "assets/mesh.scb".to_owned()),
        (2, "assets/image.tex".to_owned()),
    ]);
    let mut pool = CandidatePool::from_index(&hosts, &HashMap::new(), &donors);
    let taken = pool.take_fitting(10_000, 5_000).expect("the image");
    assert_eq!(taken.path.as_deref(), Some("assets/image.tex"));
    assert!(pool.take_fitting(10_000, 5_000).is_none());
}

#[test]
#[ignore = "reads the live game install"]
fn a_real_install_hands_the_font_slots_to_the_pool() {
    if std::env::var("BULLET_GAME_DIR").is_err() {
        return;
    }
    let game = game_dir();
    let game = game.as_path();
    let hosts =
        crate::build::wadalign::host_index::build_for(game, &HashSet::new()).expect("host index");
    let donors = unloaded_donors_for(game, &hosts);
    let pool = CandidatePool::from_index(&hosts, &HashMap::new(), &donors);
    let mut sizes: Vec<usize> = pool.slots.iter().map(|slot| slot.spec.usz).collect();
    sizes.sort_unstable_by(|a, b| b.cmp(a));
    println!(
        "hosts={:?} pool={} top={:?}",
        hosts.keys().collect::<Vec<_>>(),
        pool.len(),
        &sizes[..sizes.len().min(8)]
    );
    assert!(
        sizes.first().is_some_and(|usz| *usz > 4_000_000),
        "the font slots must reach past 4 MB for a merged multi-form skin"
    );
    assert!(
        pool.len() > UNLOADED_DONOR_PATHS.len(),
        "dynamic font donors from ux/fonts must expand the pool on any client locale"
    );
}

#[test]
fn a_slot_outside_the_donor_list_never_enters_the_pool() {
    let slots = vec![host(1, false, spec(4096, 65536, CompressionType::Zstd))];
    let pool = CandidatePool::from_index(&index(slots), &HashMap::new(), &HashMap::new());
    assert!(
        pool.is_empty(),
        "with no proven-unloaded donor the pool must stay closed"
    );
    assert_eq!(
        unloaded_donors().len(),
        UNLOADED_DONOR_PATHS.len(),
        "only the curated unloaded assets enter the static fallback donor list"
    );
}

#[test]
fn pool_excludes_shared_slots_and_keeps_pathless_ones() {
    let slots = vec![
        host(1, false, spec(4096, 65536, CompressionType::Zstd)),
        host(2, true, spec(4096, 65536, CompressionType::Zstd)),
        host(3, false, spec(4096, 65536, CompressionType::Zstd)),
    ];
    let mut paths = HashMap::new();
    paths.insert(1u64, "data/a.tex".to_string());
    paths.insert(2u64, "data/b.tex".to_string());
    let pool = CandidatePool::from_index(&index(slots), &paths, &allow(&[1, 2, 3]));
    assert_eq!(pool.len(), 2);
}

#[test]
fn a_donor_held_by_two_archives_is_always_taken_from_global() {
    for _ in 0..32 {
        let mut hosts = index(vec![host(
            1,
            false,
            spec(4096, 65536, CompressionType::Zstd),
        )]);
        let twin = HostSlot {
            wad_path: PathBuf::from("UI.wad.client"),
            ..host(1, false, spec(8192, 65536, CompressionType::Zstd))
        };
        hosts.insert("ui".to_string(), vec![twin]);
        let pool = CandidatePool::from_index(&hosts, &HashMap::new(), &allow(&[1]));
        assert_eq!(pool.len(), 1);
        assert_eq!(pool.slots[0].wad_path, PathBuf::from("Global.wad.client"));
    }
}

fn need(payload_len: usize, prefer_ext: Option<&str>) -> HostNeed<'_> {
    HostNeed {
        wad: None,
        payload_len,
        prefer_ext,
    }
}

#[test]
fn take_host_prefers_extension_then_smallest() {
    let slots = vec![
        host(1, false, spec(8192, 262144, CompressionType::Zstd)),
        host(2, false, spec(4096, 262144, CompressionType::Zstd)),
    ];
    let mut paths = HashMap::new();
    paths.insert(1u64, "data/model.dds".to_string());
    paths.insert(2u64, "data/other.bin".to_string());
    let mut pool = CandidatePool::from_index(&index(slots), &paths, &allow(&[1, 2, 3]));
    let picked = pool.take_host(&need(1024, Some("dds"))).expect("dds host");
    assert_eq!(picked.path.as_deref(), Some("data/model.dds"));
    assert_eq!(pool.len(), 1);
}

#[test]
fn take_host_returns_none_when_nothing_fits() {
    let slots = vec![host(1, false, spec(64, 128, CompressionType::Zstd))];
    let mut paths = HashMap::new();
    paths.insert(1u64, "data/a.tex".to_string());
    let mut pool = CandidatePool::from_index(&index(slots), &paths, &allow(&[1, 2, 3]));
    assert!(pool.take_host(&need(1_000_000, None)).is_none());
}

#[test]
fn released_slot_is_offered_again() {
    let slots = vec![host(1, false, spec(4096, 262144, CompressionType::Zstd))];
    let mut paths = HashMap::new();
    paths.insert(1u64, "data/a.tex".to_string());
    let mut pool = CandidatePool::from_index(&index(slots), &paths, &allow(&[1, 2, 3]));
    let taken = pool.take_host(&need(1024, None)).expect("host");
    assert!(pool.is_empty());
    pool.release(taken);
    assert_eq!(pool.len(), 1);
    assert!(pool.take_host(&need(1024, None)).is_some());
}

#[test]
fn excluded_hashes_and_slots_never_lend() {
    let slots = vec![
        host(1, false, spec(4096, 262144, CompressionType::Zstd)),
        host(2, false, spec(4096, 262144, CompressionType::Zstd)),
    ];
    let mut paths = HashMap::new();
    paths.insert(1u64, "data/a.tex".to_string());
    paths.insert(2u64, "data/b.tex".to_string());
    let mut pool = CandidatePool::from_index(&index(slots), &paths, &allow(&[1, 2, 3]));
    let mut hashes = HashSet::new();
    hashes.insert(1u64);
    pool.exclude_hashes(&hashes);
    let mut used = HashSet::new();
    used.insert((PathBuf::from("Global.wad.client"), 2u64));
    pool.exclude_slots(&used);
    assert!(pool.is_empty());
}

#[test]
fn take_host_honours_the_wanted_wad() {
    let slots = vec![host(1, false, spec(4096, 262144, CompressionType::Zstd))];
    let mut paths = HashMap::new();
    paths.insert(1u64, "data/a.tex".to_string());
    let mut pool = CandidatePool::from_index(&index(slots), &paths, &allow(&[1, 2, 3]));
    let other = PathBuf::from("Other.wad.client");
    assert!(
        pool.take_host(&HostNeed {
            wad: Some(&other),
            payload_len: 1024,
            prefer_ext: None,
        })
        .is_none()
    );
    let same = PathBuf::from("Global.wad.client");
    assert!(
        pool.take_host(&HostNeed {
            wad: Some(&same),
            payload_len: 1024,
            prefer_ext: None,
        })
        .is_some()
    );
}

#[test]
fn tft_map_excludes_tft_donor_paths() {
    crate::build::wadalign::set_active_map_id(Some(22));
    let donors = unloaded_donors_for(Path::new("nonexistent_tft_dir"), &HostIndex::new());
    crate::build::wadalign::set_active_map_id(None);
    assert!(
        donors.is_empty(),
        "TFT matches must not borrow ASSETS/UX/TFT/* donor slots"
    );
}

#[test]
fn take_host_preserves_ui_font_slots_for_heavy_payloads() {
    let ui_slot = HostSlot {
        wad_path: PathBuf::from("UI.wad.client"),
        path_hash: 10,
        data_offset: 10,
        spec: spec(4_000_000, 8_000_000, CompressionType::Zstd),
        shared: false,
    };
    let global_slot = HostSlot {
        wad_path: PathBuf::from("Global.wad.client"),
        path_hash: 11,
        data_offset: 11,
        spec: spec(1_200_000, 2_000_000, CompressionType::Zstd),
        shared: false,
    };
    let mut hosts = HostIndex::new();
    hosts.insert("UI".to_string(), vec![ui_slot]);
    hosts.insert("Global".to_string(), vec![global_slot]);
    let mut donors = HashMap::new();
    donors.insert(10u64, "assets/ux/fonts/font.ttf".to_string());
    donors.insert(11u64, "assets/global/donor.tex".to_string());
    let mut pool = CandidatePool::from_index(&hosts, &HashMap::new(), &donors);

    let small = pool.take_host(&need(500_000, None)).expect("small pick");
    assert_eq!(small.wad_path, PathBuf::from("Global.wad.client"));

    let heavy = pool.take_host(&need(2_600_000, None)).expect("heavy pick");
    assert_eq!(heavy.wad_path, PathBuf::from("UI.wad.client"));
}

#[test]
#[ignore = "reads the installed game; set BULLET_GAME_DIR"]
fn global_donor_slots_exist_in_the_installed_game() {
    if std::env::var("BULLET_GAME_DIR").is_err() {
        panic!("set BULLET_GAME_DIR to the League of Legends folder");
    }
    let wad = game_dir()
        .join("DATA")
        .join("FINAL")
        .join("Global.wad.client");
    let file = bullet_wad::WadFile::open_toc_only(&wad).expect("open Global.wad.client");
    let mut offsets: HashMap<usize, usize> = HashMap::new();
    for entry in file.toc() {
        *offsets.entry(entry.offset).or_default() += 1;
    }
    let by_hash: HashMap<u64, &bullet_wad::wad::WadEntry> =
        file.toc().map(|e| (e.path_hash, e)).collect();
    let mut present = 0usize;
    for path in UNLOADED_DONOR_PATHS {
        let hash = bullet_wad::hash::wad_path_hash(path);
        match by_hash.get(&hash) {
            Some(e) => {
                present += 1;
                println!(
                    "PRESENT {hash:016x} kind={:?} usz={} csz={} subchunks={} shared={} {path}",
                    e.compression,
                    e.uncompressed_size,
                    e.compressed_size,
                    e.subchunk_count,
                    offsets.get(&e.offset).copied().unwrap_or(0) > 1,
                );
            }
            None => println!("ABSENT  {hash:016x} {path}"),
        }
    }
    println!(
        "donors present {present}/{} in {}",
        UNLOADED_DONOR_PATHS.len(),
        wad.display()
    );
}
