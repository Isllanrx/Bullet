use super::*;
use bullet_wad::align::SlotSpec;
use xxhash_rust::xxh3::xxh3_64;

mod fit;

fn slot(hash: u64, csz: usize, checksum: u64, kind: CompressionType) -> HostSlot {
    HostSlot {
        wad_path: PathBuf::from("Game.wad.client"),
        path_hash: hash,
        data_offset: 4096,
        spec: SlotSpec {
            csz,
            usz: csz,
            checksum,
            kind,
        },
        shared: false,
    }
}

fn index(slot: HostSlot) -> HostIndex {
    let mut idx = HostIndex::new();
    idx.insert("Game.wad.client".to_string(), vec![slot]);
    idx
}

#[test]
fn identical_checksum_is_skipped_without_placement() {
    let checksum = 0xABCD_1234_5678_9999;
    let hosts = index(slot(0x42, 8192, checksum, CompressionType::Zstd));
    let entry = ModEntry {
        path: "x.bin".to_string(),
        hash: 0x42,
        game_wad: None,
        data: vec![1, 2, 3],
        compression: CompressionType::Zstd,
        uncompressed_size: 3,
        checksum,
    };
    let outcome =
        compute(&hosts, &[entry], &std::sync::atomic::AtomicBool::new(false)).expect("compute");
    assert!(outcome.placements.is_empty());
    assert!(outcome.overflow.is_empty());
    assert_eq!(outcome.satisfied, 1);
}

#[test]
fn an_entry_without_its_own_slot_becomes_overflow() {
    let hosts = index(slot(0x1, 8192, 0, CompressionType::Zstd));
    let entry = ModEntry {
        path: "new.dds".to_string(),
        hash: 0xFEED,
        game_wad: None,
        data: vec![1, 2, 3],
        compression: CompressionType::Zstd,
        uncompressed_size: 3,
        checksum: 7,
    };
    let outcome =
        compute(&hosts, &[entry], &std::sync::atomic::AtomicBool::new(false)).expect("compute");
    assert!(outcome.placements.is_empty());
    assert_eq!(outcome.overflow.len(), 1);
}

#[test]
fn an_entry_too_large_for_its_own_slot_becomes_overflow() {
    let hosts = index(slot(0x9, 512, 0x1234, CompressionType::Zstd));
    let entry = ModEntry {
        path: "big.dds".to_string(),
        hash: 0x9,
        game_wad: None,
        data: vec![0x7Au8; 400_000],
        compression: CompressionType::Zstd,
        uncompressed_size: 400_000,
        checksum: 0xFFFF,
    };
    let outcome =
        compute(&hosts, &[entry], &std::sync::atomic::AtomicBool::new(false)).expect("compute");
    assert!(outcome.placements.is_empty());
    assert_eq!(outcome.overflow.len(), 1);
}

#[test]
fn an_own_slot_chunk_decompresses_to_the_slot_size_exactly() {
    let payload: Vec<u8> = (0..4000u32)
        .map(|i| (i.wrapping_mul(2654435761) >> 24) as u8)
        .collect();
    let compressed = zstd::bulk::compress(&payload, 3).expect("zstd");
    let csz = 8192usize;
    let slot_checksum = 0x0011_2233_4455_6677;
    let hosts = index(slot(0x7, csz, slot_checksum, CompressionType::Zstd));
    let entry = ModEntry {
        path: "mod.bin".to_string(),
        hash: 0x7,
        game_wad: None,
        data: compressed.clone(),
        compression: CompressionType::Zstd,
        uncompressed_size: payload.len(),
        checksum: xxh3_64(&compressed),
    };
    let outcome =
        compute(&hosts, &[entry], &std::sync::atomic::AtomicBool::new(false)).expect("compute");
    assert_eq!(outcome.placements.len(), 1);
    let placement = &outcome.placements[0];
    assert_eq!(placement.chunk.len(), csz);
    assert_eq!(xxh3_64(&placement.chunk), slot_checksum);
    let decoded = zstd::decode_all(&placement.chunk[..]).expect("decode");
    assert_eq!(decoded.len(), csz);
    assert_eq!(&decoded[..payload.len()], &payload[..]);
}

#[test]
fn shared_slot_is_written_once_when_all_sharers_replace_with_identical_bytes() {
    let payload = vec![0x44u8; 2000];
    let compressed = zstd::bulk::compress(&payload, 3).expect("zstd");
    let ck = 0x9988_7766_5544_3322u64;
    let mut s1 = slot(0x10, 4096, ck, CompressionType::Zstd);
    s1.shared = true;
    let mut s2 = slot(0x20, 4096, ck, CompressionType::Zstd);
    s2.shared = true;
    let mut hosts = HostIndex::new();
    hosts.insert("map11".to_owned(), vec![s1, s2]);

    let make = |h: u64| ModEntry {
        path: format!("map_{h}.mapgeo"),
        hash: h,
        game_wad: Some(PathBuf::from("Game.wad.client")),
        data: compressed.clone(),
        compression: CompressionType::Zstd,
        uncompressed_size: payload.len(),
        checksum: xxh3_64(&compressed),
    };
    let outcome = compute(
        &hosts,
        &[make(0x10), make(0x20)],
        &std::sync::atomic::AtomicBool::new(false),
    )
    .expect("compute");
    assert_eq!(outcome.placements.len(), 1);
    assert!(outcome.overflow.is_empty());
    assert!(outcome.placed_entries.contains(&0x10));
    assert!(outcome.placed_entries.contains(&0x20));
}

#[test]
fn sub_character_bin_goes_in_map_copy_too() {
    let bin = bullet_wad::prop::serialize_prop_file(&bullet_wad::prop::PropFile {
        version: 3,
        links: Vec::new(),
        entries: Vec::new(),
    })
    .expect("prop");
    let compressed = zstd::bulk::compress(&bin, 3).expect("zstd");
    let hash = 0x55AA_1122_3344_5566u64;
    let champ_slot = HostSlot {
        wad_path: PathBuf::from("Champions/Malzahar.wad.client"),
        path_hash: hash,
        data_offset: 1000,
        spec: SlotSpec {
            csz: 4096,
            usz: 4096,
            checksum: 0x1111,
            kind: CompressionType::Zstd,
        },
        shared: false,
    };
    let map_slot = HostSlot {
        wad_path: PathBuf::from("Maps/Shipping/Map11.wad.client"),
        path_hash: hash,
        data_offset: 2000,
        spec: SlotSpec {
            csz: 4096,
            usz: 4096,
            checksum: 0x2222,
            kind: CompressionType::Zstd,
        },
        shared: false,
    };
    let mut hosts = HostIndex::new();
    hosts.insert("malzahar".to_owned(), vec![champ_slot]);
    hosts.insert("map11".to_owned(), vec![map_slot]);

    let entry = ModEntry {
        path: "data/characters/malzaharvoidling/skins/skin0.bin".to_owned(),
        hash,
        game_wad: Some(PathBuf::from("Champions/Malzahar.wad.client")),
        data: compressed.clone(),
        compression: CompressionType::Zstd,
        uncompressed_size: bin.len(),
        checksum: xxh3_64(&compressed),
    };
    let outcome =
        compute(&hosts, &[entry], &std::sync::atomic::AtomicBool::new(false)).expect("compute");
    assert_eq!(outcome.placements.len(), 2);
}

#[test]
fn a_payload_one_slot_refused_is_not_compressed_again_for_an_identical_slot() {
    let hash = 0x5151;
    let copies = 6usize;
    let mut hosts = HostIndex::new();
    for i in 0..copies {
        let wad = format!("Champ{i}.wad.client");
        let mut shared = slot(hash, 64, 0x77, CompressionType::Zstd);
        shared.wad_path = PathBuf::from(&wad);
        shared.spec.usz = 4096;
        shared.shared = true;
        hosts.insert(wad, vec![shared]);
    }
    let mut state = 9u32;
    let noise: Vec<u8> = (0..4000)
        .map(|_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 24) as u8
        })
        .collect();
    let entries: Vec<ModEntry> = (0..copies)
        .map(|i| ModEntry {
            path: String::new(),
            hash,
            game_wad: Some(PathBuf::from(format!("Champ{i}.wad.client"))),
            data: zstd::bulk::compress(&noise, 3).expect("zstd"),
            compression: CompressionType::Zstd,
            uncompressed_size: noise.len(),
            checksum: 1,
        })
        .collect();

    let before = bullet_wad::align::peek_align_stats().calls;
    let outcome =
        compute(&hosts, &entries, &std::sync::atomic::AtomicBool::new(false)).expect("compute");
    let calls = bullet_wad::align::peek_align_stats().calls - before;
    assert_eq!(outcome.overflow.len(), copies, "the payload fits no copy");
    assert_eq!(
        calls, copies as u64,
        "one attempt per copy of the entry, not one per copy and slot"
    );
}
