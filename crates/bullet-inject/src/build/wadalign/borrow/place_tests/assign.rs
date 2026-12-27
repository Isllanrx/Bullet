use super::*;
use crate::build::wadalign::borrow::banks::{BankDonor, BankKind};
use std::collections::HashSet;

fn spec(csz: usize, usz: usize) -> SlotSpec {
    SlotSpec {
        csz,
        usz,
        checksum: 0,
        kind: CompressionType::Zstd,
    }
}

fn pool_of(specs: &[SlotSpec]) -> CandidatePool {
    let mut hosts = crate::build::wadalign::host_index::HostIndex::new();
    let slots: Vec<HostSlot> = specs
        .iter()
        .zip(1u64..)
        .map(|(spec, i)| HostSlot {
            wad_path: PathBuf::from("Global.wad.client"),
            path_hash: i,
            data_offset: i << 24,
            spec: *spec,
            shared: false,
        })
        .collect();
    let donors = slots
        .iter()
        .map(|slot| (slot.path_hash, format!("data/donor_{}.tex", slot.path_hash)))
        .collect();
    hosts.insert("Global".to_string(), slots);
    CandidatePool::from_index(&hosts, &HashMap::new(), &donors)
}

fn noise(len: usize) -> Vec<u8> {
    let mut state = 11u32;
    (0..len)
        .map(|_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 24) as u8
        })
        .collect()
}

fn hosted(pool: &mut CandidatePool, payloads: &[Vec<u8>]) -> BorrowOutcome {
    let entries: Vec<ModEntry> = payloads
        .iter()
        .zip(1u64..)
        .map(|(payload, i)| {
            entry(
                &format!("data/{i}_events.bnk"),
                0x100 + i,
                payload,
                Some("Champions/Ahri.wad.client"),
            )
        })
        .collect();
    host_overflow(
        pool,
        &entries.iter().collect::<Vec<_>>(),
        &AtomicBool::new(false),
    )
}

#[test]
fn a_flexible_file_leaves_the_only_fitting_slot_to_another() {
    let mut pool = pool_of(&[spec(100_000, 131_084), spec(20_000, 262_156)]);
    let outcome = hosted(&mut pool, &[vec![7u8; 120_000], noise(90_000)]);
    assert_eq!(outcome.placements.len(), 2, "both files have a slot");
    assert_eq!(outcome.redirects[&0x102].path_hash, 1);
}

#[test]
fn a_small_mesh_leaves_the_large_slot_to_a_large_file() {
    let mut pool = pool_of(&[spec(30_000, 65_548), spec(250_000, 262_156)]);
    let mut mesh = vec![0x33, 0x22, 0x11, 0x00];
    mesh.extend(noise(10_000));
    let outcome = hosted(&mut pool, &[mesh, noise(200_000)]);
    assert_eq!(outcome.placements.len(), 2);
    assert_eq!(outcome.redirects[&0x101].path_hash, 1);
}

#[test]
fn a_merged_mesh_still_gets_the_one_large_slot() {
    let mut pool = pool_of(&[spec(30_000, 65_548), spec(2_600_000, 2_700_000)]);
    let mut mesh = vec![0x33, 0x22, 0x11, 0x00];
    mesh.extend(noise(2_500_000));
    let outcome = hosted(&mut pool, &[noise(20_000), noise(60_000), mesh]);
    assert_eq!(outcome.redirects[&0x103].path_hash, 2);
    assert_eq!(outcome.placements.len(), 2);
}

#[test]
fn a_bank_repeated_under_two_names_takes_one_donor() {
    let mut bank = b"BKHD".to_vec();
    bank.extend_from_slice(&20u32.to_le_bytes());
    bank.extend_from_slice(&[1u8; 20]);
    bank.extend(noise(4_000));
    let donor = |i: u64| BankDonor {
        wad_path: PathBuf::from("Champions/Ahri.wad.client"),
        path_hash: i,
        path: format!("assets/sounds/{i}_sfx_events.bnk"),
        data_offset: i << 24,
        spec: spec(20_000, 40_000),
        kind: BankKind::Events,
        tier: 1,
    };
    let mut pool = CandidatePool::default().with_banks(vec![donor(1), donor(2)], HashSet::new());
    let outcome = hosted(&mut pool, &[bank.clone(), bank]);
    assert_eq!(outcome.placements.len(), 1);
    assert_eq!(outcome.redirects.len(), 2);
}

#[test]
fn a_static_mesh_gets_the_large_slot_before_a_texture_that_can_shrink() {
    let mut pool = pool_of(&[spec(250_000, 262_156)]);
    let mut mesh = b"r3d2Mesh".to_vec();
    mesh.extend(noise(200_000));
    let mut texture = b"DDS ".to_vec();
    texture.extend(noise(220_000));
    let outcome = hosted(&mut pool, &[texture, mesh]);
    assert_eq!(outcome.redirects[&0x102].path_hash, 1);
}
