use super::*;
use crate::build::wadalign::borrow::BorrowTarget;
use crate::build::wadalign::host_index::HostSlot;
use bullet_wad::align::SlotSpec;
use bullet_wad::hash::wad_path_hash;
use std::path::PathBuf;

const CHAMP_WAD: &str = "Game/DATA/FINAL/Champions/Viego.wad.client";
const MAP11_WAD: &str = "Game/DATA/FINAL/Maps/Shipping/Map11.wad.client";
const EVENTS: &str =
    "assets/sounds/wwise2016/sfx/characters/viego/skins/base/viego_base_sfx_events.bnk";
const DONOR: &str = "assets/sounds/wwise2016/sfx/shared/mode_ruby_global_sfx_events.bnk";

fn bank(id: u32) -> Vec<u8> {
    let mut out = b"BKHD".to_vec();
    out.extend_from_slice(&8u32.to_le_bytes());
    out.extend_from_slice(&0x8Cu32.to_le_bytes());
    out.extend_from_slice(&id.to_le_bytes());
    out.extend_from_slice(&[0u8; 48]);
    out
}

fn entry(path: &str, data: Vec<u8>, compression: CompressionType) -> ModEntry {
    ModEntry {
        path: path.to_owned(),
        hash: wad_path_hash(path),
        game_wad: Some(PathBuf::from(CHAMP_WAD)),
        uncompressed_size: data.len(),
        data,
        compression,
        checksum: 0,
    }
}

fn slot(wad: &str, path: &str, offset: u64) -> HostSlot {
    HostSlot {
        wad_path: PathBuf::from(wad),
        path_hash: wad_path_hash(path),
        data_offset: offset,
        spec: SlotSpec {
            csz: 4096,
            usz: 4096,
            checksum: 1,
            kind: CompressionType::Zstd,
        },
        shared: false,
    }
}

fn placement(wad: &str, offset: u64) -> Placement {
    Placement {
        wad_path: PathBuf::from(wad),
        data_offset: offset,
        checksum: 1,
        chunk: Vec::new(),
    }
}

fn hosts(slots: Vec<HostSlot>) -> HostIndex {
    let mut index = HostIndex::new();
    index.insert("all".to_owned(), slots);
    index
}

fn borrowed_into_map11() -> (
    HostIndex,
    Vec<ModEntry>,
    HashSet<u64>,
    Redirects,
    Vec<Placement>,
) {
    let mod_bank = entry(EVENTS, bank(7), CompressionType::Raw);
    let placed = HashSet::from([mod_bank.hash]);
    let redirects = Redirects::from([(
        mod_bank.hash,
        BorrowTarget {
            path_hash: wad_path_hash(DONOR),
            path: Some(DONOR.to_owned()),
        },
    )]);
    (
        hosts(vec![slot(MAP11_WAD, DONOR, 900)]),
        vec![mod_bank],
        placed,
        redirects,
        vec![placement(MAP11_WAD, 900)],
    )
}

#[test]
fn a_bank_borrowed_into_a_map_wad_the_match_does_not_mount_is_reported() {
    let (hosts, entries, placed, redirects, placements) = borrowed_into_map11();
    let aram = audit(&hosts, &entries, &placed, &redirects, &placements, Some(12));
    assert_eq!(aram.off_map.len(), 1);
    assert!(aram.off_map[0].contains("Map11.wad.client"));
    assert!(aram.off_map[0].contains(&format!("{:#010x}", wwise_hash(bank_stem(DONOR)))));
    let unknown = audit(&hosts, &entries, &placed, &redirects, &placements, None);
    assert_eq!(unknown.off_map.len(), 1);
    let rift = audit(&hosts, &entries, &placed, &redirects, &placements, Some(11));
    assert!(rift.off_map.is_empty());
}

#[test]
fn a_bank_in_the_champion_wad_with_a_map_twin_is_always_mounted() {
    let own = entry(EVENTS, bank(7), CompressionType::Raw);
    let placed = HashSet::from([own.hash]);
    let index = hosts(vec![
        slot(CHAMP_WAD, EVENTS, 10),
        slot(MAP11_WAD, EVENTS, 20),
    ]);
    let placements = vec![placement(CHAMP_WAD, 10), placement(MAP11_WAD, 20)];
    let found = audit(
        &index,
        &[own],
        &placed,
        &Redirects::new(),
        &placements,
        Some(12),
    );
    assert_eq!(found, BankAudit::default());
}

#[test]
fn two_loaded_banks_with_one_wwise_id_are_reported_with_both_paths() {
    let other =
        "assets/sounds/wwise2016/sfx/characters/viego/skins/skin43/viego_skin43_sfx_events.bnk";
    let packed = zstd::bulk::compress(&bank(7), 3).expect("compress");
    let first = entry(EVENTS, bank(7), CompressionType::Raw);
    let second = entry(other, packed, CompressionType::Zstd);
    let placed = HashSet::from([first.hash, second.hash]);
    let found = audit(
        &hosts(Vec::new()),
        &[first, second],
        &placed,
        &Redirects::new(),
        &[],
        Some(11),
    );
    assert_eq!(found.shared_ids.len(), 1);
    assert!(found.shared_ids[0].starts_with("0x00000007: "));
    assert!(found.shared_ids[0].contains(EVENTS) && found.shared_ids[0].contains(other));
}

#[test]
fn a_retargeted_bank_takes_the_donor_id_for_the_shared_id_check() {
    let (hosts, mut entries, mut placed, redirects, placements) = borrowed_into_map11();
    let clash = entry(
        "assets/sounds/wwise2016/sfx/characters/viego/skins/skin01/viego_skin01_sfx_events.bnk",
        bank(wwise_hash(bank_stem(DONOR))),
        CompressionType::Raw,
    );
    placed.insert(clash.hash);
    entries.push(clash);
    let found = audit(&hosts, &entries, &placed, &redirects, &placements, Some(11));
    assert_eq!(found.shared_ids.len(), 1);
    assert!(found.shared_ids[0].contains(DONOR));
}

#[test]
fn distinct_bank_ids_and_unplaced_or_non_bank_entries_raise_nothing() {
    let first = entry(EVENTS, bank(7), CompressionType::Raw);
    let unplaced = entry("a/unplaced_events.bnk", bank(7), CompressionType::Raw);
    let texture = entry(
        "a/t.tex",
        b"TEX\0 not a bank at all".to_vec(),
        CompressionType::Raw,
    );
    let second = entry("a/other_events.bnk", bank(8), CompressionType::Raw);
    let placed = HashSet::from([first.hash, texture.hash, second.hash]);
    let found = audit(
        &hosts(Vec::new()),
        &[first, unplaced, texture, second],
        &placed,
        &Redirects::new(),
        &[],
        Some(11),
    );
    assert_eq!(found, BankAudit::default());
}
