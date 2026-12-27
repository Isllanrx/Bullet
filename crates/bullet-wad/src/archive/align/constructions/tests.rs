use super::{Construction, choose_construction, prefix_budget, solve_xxh3_64_suffix};
use crate::align::{SKIP_MAGIC, SKIPPABLE_HEADER, align_zstd_compressed};
use xxhash_rust::xxh3::xxh3_64;

const TARGET: u64 = 0x0F1E_2D3C_4B5A_6978;

fn noise(len: usize, seed: u64) -> Vec<u8> {
    let mut state = seed | 1;
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 29) as u8
        })
        .collect()
}

#[test]
fn the_smallest_slots_take_a_prefix_up_to_their_third_stripe() {
    for csz in [262usize, 268, 269, 270, 271] {
        assert_eq!(prefix_budget(csz), 160, "budget of a {csz}-byte slot");
    }
}

#[test]
fn mid32_keeps_every_byte_outside_its_window() {
    let (total, prefix_len) = (262usize, 160usize);
    assert_eq!(
        choose_construction(prefix_len, total),
        Some(Construction::Mid32)
    );
    let prefix = noise(prefix_len, 7);
    let filler = noise(total - prefix_len, 11);
    let solved = solve_xxh3_64_suffix(&prefix, total, TARGET, &filler).expect("mid32 solve");
    assert_eq!(xxh3_64(&solved), TARGET);
    assert_eq!(&solved[..prefix_len], &prefix[..]);
    assert_eq!(&solved[192..], &filler[32..], "bytes past the window stay");
}

#[test]
fn every_length_solves_at_its_full_budget() {
    for total in 241usize..2200 {
        let budget = prefix_budget(total);
        if budget == 0 {
            continue;
        }
        let prefix = noise(budget, total as u64);
        let filler = vec![0u8; total - budget];
        let solved = solve_xxh3_64_suffix(&prefix, total, TARGET, &filler)
            .unwrap_or_else(|e| panic!("total {total} budget {budget}: {e}"));
        assert_eq!(xxh3_64(&solved), TARGET, "hash at total {total}");
        assert_eq!(&solved[..budget], &prefix[..], "prefix at total {total}");
    }
}

#[test]
fn earlier_constructions_keep_their_prefixes() {
    assert_eq!(choose_construction(64, 262), Some(Construction::Tail));
    assert_eq!(choose_construction(200, 5000), Some(Construction::Tail));
    assert_eq!(choose_construction(100, 4100), Some(Construction::Block));
    assert_eq!(choose_construction(4992, 5024), Some(Construction::Last32));
    assert_eq!(choose_construction(161, 262), None);
}

#[test]
fn a_262_byte_slot_hosts_a_152_byte_frame_behind_a_skippable_frame() {
    let mut payload = b"PROP".to_vec();
    payload.extend(noise(130, 3));
    let frame = zstd::bulk::compress(&payload, 19).expect("zstd");
    assert!(
        frame.len() + SKIPPABLE_HEADER > 64 && frame.len() + SKIPPABLE_HEADER <= 160,
        "frame of {} bytes",
        frame.len()
    );
    let chunk = align_zstd_compressed(&frame, 262, TARGET).expect("aligned into 262 bytes");
    assert_eq!(chunk.len(), 262);
    assert_eq!(xxh3_64(&chunk), TARGET);
    assert_eq!(
        &chunk[frame.len()..frame.len() + 4],
        &SKIP_MAGIC.to_le_bytes()
    );
    assert_eq!(zstd::decode_all(&chunk[..]).expect("decode"), payload);
}
