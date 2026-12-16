use super::cache::{Hit, Store, chunk_name, chunks, tmp_name};
use super::*;
use std::path::PathBuf;
use std::sync::OnceLock;

fn shared_cache_dir() -> &'static PathBuf {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("bullet-align-cache-{}", std::process::id()));
        set_large_chunk_cache_dir(&dir);
        dir
    })
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("bullet-align-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir); // ignore-ok: a fresh scratch folder per test
    dir
}

fn mixed(len: usize, seed: u64) -> Vec<u8> {
    let mut state = seed | 1;
    (0..len)
        .map(|i| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            if (i / 64) % 3 == 0 {
                (state >> 33) as u8
            } else {
                (i % 251) as u8
            }
        })
        .collect()
}

#[test]
fn align_calls_and_compression_attempts_are_counted_per_thread_and_reset_on_take() {
    let _ = take_align_stats(); // ignore-ok: clears counters left by earlier work on this thread
    let payload = mixed(4096, 0x51);
    let _ = align_zstd_chunk(&payload, 600, payload.len(), 0x1234); // ignore-ok: only the counters are checked
    let _ = align_raw_chunk(&payload, 64, 0x1234); // ignore-ok: a too-small raw slot is rejected before solving

    let stats = take_align_stats();
    assert_eq!(stats.calls, 2);
    assert!(stats.zstd_attempts >= 1);
    assert_eq!(stats.mem_hits + stats.disk_hits, 0);
    assert_eq!(stats.misses, 1);
    assert_eq!(take_align_stats(), AlignStats::default());
}

#[test]
fn a_small_payload_aligned_twice_is_served_from_the_cache_without_compressing() {
    shared_cache_dir();
    let payload = mixed(20_000, 0x77);
    let (csz, usz, checksum) = (16_384, payload.len(), 0xC0FF_EE01);
    let _ = take_align_stats(); // ignore-ok: clears counters left by earlier work on this thread
    let first = align_zstd_chunk(&payload, csz, usz, checksum).expect("align");
    let cold = take_align_stats();
    let second = align_zstd_chunk(&payload, csz, usz, checksum).expect("align again");
    let warm = take_align_stats();

    assert_eq!(cold.misses, 1);
    assert_eq!(warm.mem_hits + warm.disk_hits, 1);
    assert_eq!(warm.zstd_attempts + warm.ldm_attempts, 0);
    assert_eq!(first, second);
    assert_eq!(zstd::decode_all(&second[..]).expect("decode"), payload);
}

#[test]
fn a_tampered_disk_entry_is_rejected_rebuilt_and_still_decodes_to_the_payload() {
    let dir = shared_cache_dir();
    let payload = mixed(12_000, 0x99);
    let (csz, usz, checksum) = (9_000, payload.len(), 0xC0FF_EE02);
    let name = chunk_name(csz, usz, checksum, xxhash_rust::xxh3::xxh3_64(&payload));
    let other = align_zstd_chunk(&mixed(12_000, 0x42), csz, usz, checksum).expect("align");
    std::fs::write(dir.join("wad_chunks_v1").join(&name), &other).expect("plant entry");
    chunks().forget_memory();

    let _ = take_align_stats(); // ignore-ok: clears counters left by earlier work on this thread
    let aligned = align_zstd_chunk(&payload, csz, usz, checksum).expect("align");
    let stats = take_align_stats();
    assert_eq!(stats.disk_hits, 0, "same size and checksum, other content");
    assert_eq!(stats.misses, 1);
    assert_eq!(aligned.len(), csz);
    assert_eq!(xxhash_rust::xxh3::xxh3_64(&aligned), checksum);
    assert_eq!(zstd::decode_all(&aligned[..]).expect("decode"), payload);
    let rewritten = std::fs::read(dir.join("wad_chunks_v1").join(&name)).expect("rewritten");
    assert_eq!(rewritten, aligned);

    chunks().forget_memory();
    let _ = take_align_stats(); // ignore-ok: clears counters left by earlier work on this thread
    let again = align_zstd_chunk(&payload, csz, usz, checksum).expect("align from disk");
    assert_eq!(take_align_stats().disk_hits, 1);
    assert_eq!(again, aligned);
}

#[test]
fn cached_and_fresh_alignments_decode_to_identical_bytes_for_random_payloads() {
    shared_cache_dir();
    let mut state = 0x1234_5678_9ABC_DEF1u64;
    for round in 0..24u64 {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let len = 1_024 + (state % 60_000) as usize;
        let payload = mixed(len, state);
        let csz = (len - len / 8).max(1_200);
        let checksum = state.rotate_left(17) ^ round;
        let Ok(fresh) = align_zstd_chunk(&payload, csz, len, checksum) else {
            continue;
        };
        let cached = align_zstd_chunk(&payload, csz, len, checksum).expect("cached");
        for chunk in [&fresh, &cached] {
            assert_eq!(chunk.len(), csz);
            assert_eq!(xxhash_rust::xxh3::xxh3_64(chunk), checksum);
            assert_eq!(zstd::decode_all(&chunk[..]).expect("decode"), payload);
        }
        assert_eq!(fresh, cached);
    }
}

#[test]
fn the_memory_store_evicts_the_least_recently_used_entry_past_its_byte_cap() {
    let store = Store::new(100, u64::MAX);
    store.put("a", &[1u8; 40]);
    store.put("b", &[2u8; 40]);
    assert!(store.get("a", 40, |_| true).is_some());
    store.put("c", &[3u8; 40]);

    assert!(store.memory_bytes() <= 100);
    assert_eq!(
        store.get("a", 40, |_| true).map(|(_, h)| h),
        Some(Hit::Memory)
    );
    assert!(
        store.get("b", 40, |_| true).is_none(),
        "b was the least recently used"
    );
    assert_eq!(
        store.get("c", 40, |_| true).map(|(b, _)| b),
        Some(vec![3u8; 40])
    );
}

#[test]
fn the_disk_store_serves_after_restart_rejects_failed_checks_and_stays_under_its_cap() {
    let dir = scratch("store");
    let store = Store::new(1 << 20, 100);
    store.set_dir(dir.clone());
    store.put("a", &[1u8; 40]);
    store.forget_memory();
    assert_eq!(
        store.get("a", 40, |_| true),
        Some((vec![1u8; 40], Hit::Disk))
    );
    store.forget_memory();
    assert!(store.get("a", 40, |_| false).is_none());
    assert!(!dir.join("a").exists(), "a rejected entry is deleted");

    for name in ["b", "c", "d", "e"] {
        store.put(name, &[7u8; 40]);
    }
    let on_disk: u64 = std::fs::read_dir(&dir)
        .expect("dir")
        .flatten()
        .filter_map(|e| e.metadata().ok())
        .map(|m| m.len())
        .sum();
    assert!(
        on_disk <= 100,
        "disk cache trimmed to its cap, holds {on_disk}"
    );
    let _ = std::fs::remove_dir_all(&dir); // ignore-ok: test scratch cleanup
}

#[test]
fn a_disk_entry_of_the_wrong_size_is_dropped_before_it_is_read_or_verified() {
    let dir = scratch("size");
    let store = Store::new(1 << 20, u64::MAX);
    store.set_dir(dir.clone());
    std::fs::write(dir.join("short"), [9u8; 39]).expect("write");
    let checked = std::cell::Cell::new(false);
    let served = store.get("short", 40, |_| {
        checked.set(true);
        true
    });
    assert!(served.is_none());
    assert!(
        !checked.get(),
        "verification never sees bytes of the wrong size"
    );
    assert!(
        !dir.join("short").exists(),
        "the truncated entry is deleted"
    );

    store.put("whole", &[3u8; 40]);
    store.forget_memory();
    assert!(store.get("whole", 40, |_| true).is_some());
    store.forget_memory();
    assert!(
        store.get("whole", 40, |_| false).is_none(),
        "verification still runs"
    );
    let _ = std::fs::remove_dir_all(&dir); // ignore-ok: test scratch cleanup
}

#[test]
fn every_put_writes_through_its_own_temporary_file() {
    let first = tmp_name("a.zst");
    let second = tmp_name("a.zst");
    assert_ne!(first, second);
    let pid = std::process::id().to_string();
    assert!(first.starts_with("a.zst.") && first.ends_with(".tmp") && first.contains(&pid));
}
