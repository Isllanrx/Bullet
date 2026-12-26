use super::warm::{MAX_WARM, merge_bounded, read_levels, remember_warm, warm_attempt};
use super::*;
use crate::align::chunk::stats::take_align_stats;

fn text(len: usize, seed: u64) -> Vec<u8> {
    let words: [&[u8]; 8] = [
        b"skin ",
        b"champion ",
        b"loading ",
        b"screen ",
        b"name ",
        b"chroma ",
        b"prestige ",
        b"\n",
    ];
    let mut state = seed | 1;
    let mut out = Vec::with_capacity(len);
    while out.len() < len {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        if state % 5 == 0 {
            out.push((state >> 40) as u8);
        } else {
            out.extend_from_slice(words[(state >> 20) as usize % words.len()]);
        }
    }
    out.truncate(len);
    out
}

fn sizes(payload: &[u8]) -> Vec<usize> {
    ZSTD_LEVELS
        .iter()
        .map(|&level| {
            zstd::bulk::compress(payload, level)
                .expect("compress")
                .len()
        })
        .collect()
}

fn slot_where_level_first_fits(a: &[u8], b: &[u8], from: usize) -> Option<(usize, usize)> {
    let (sa, sb) = (sizes(a), sizes(b));
    (from..ZSTD_LEVELS.len()).find_map(|idx| {
        let target = sa[idx].max(sb[idx]) + SKIPPABLE_HEADER;
        let csz = (target..target + 4096).find(|&c| prefix_budget(c) >= target)?;
        let budget = prefix_budget(csz);
        let a_first = sa.iter().position(|&n| fits(n, budget));
        (a_first == Some(idx) && !fits(sb[0], budget)).then_some((csz, idx))
    })
}

#[test]
fn a_slot_remembers_the_level_that_fit_and_tries_it_first_next_time() {
    let first = text(24 * 1024, 0xA1);
    let second = text(24 * 1024, 0xB2);
    let (csz, idx) =
        slot_where_level_first_fits(&first, &second, 1).expect("a slot between levels");
    let level = ZSTD_LEVELS[idx];
    let checksum = 0xFEED_0001;
    let usz = first.len();

    let _ = take_align_stats(); // ignore-ok: clears counters left by earlier work on this thread
    let frame = fit_frame(&first, csz, usz, checksum, None).expect("first payload fits");
    let cold = take_align_stats();
    assert!(cold.zstd_attempts >= 2, "the cold slot climbs the ladder");
    assert_eq!(cold.warm_hits, 0);
    assert_eq!(zstd::decode_all(&frame[..]).expect("decode"), first);
    assert_eq!(
        warm_attempt((csz, usz, checksum)),
        Some(Attempt {
            level,
            window_log: 0
        })
    );

    let frame = fit_frame(&second, csz, usz, checksum, None).expect("second payload fits");
    let warm = take_align_stats();
    assert_eq!(
        warm.zstd_attempts, 1,
        "the warm slot starts at the remembered level"
    );
    assert_eq!(warm.warm_hits, 1);
    assert_eq!(zstd::decode_all(&frame[..]).expect("decode"), second);
}

#[test]
fn a_warm_level_that_no_longer_fits_falls_back_to_the_full_ladder() {
    let payload = text(24 * 1024, 0xC3);
    let (csz, idx) =
        slot_where_level_first_fits(&payload, &payload, 2).expect("a slot only a high level fits");
    let checksum = 0xFEED_0002;
    let usz = payload.len();
    remember_warm(
        (csz, usz, checksum),
        Attempt {
            level: ZSTD_LEVELS[0],
            window_log: 0,
        },
    );

    let _ = take_align_stats(); // ignore-ok: clears counters left by earlier work on this thread
    let frame = fit_frame(&payload, csz, usz, checksum, None).expect("a high level fits");
    let stats = take_align_stats();
    assert_eq!(stats.warm_hits, 0);
    assert_eq!(
        stats.zstd_attempts,
        idx as u64 + 1,
        "the warm miss is reused as the ladder's first level"
    );
    assert_eq!(zstd::decode_all(&frame[..]).expect("decode"), payload);
    assert_eq!(
        warm_attempt((csz, usz, checksum)).map(|a| a.level),
        Some(ZSTD_LEVELS[idx])
    );
}

#[test]
fn the_warm_level_file_keeps_valid_lines_and_compacts_when_mostly_stale() {
    let dir = std::env::temp_dir().join(format!("bullet-warm-levels-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let path = dir.join("levels.txt");
    let mut body = String::new();
    for _ in 0..80 {
        body.push_str("100 200 00000000000000ff 6 0\n");
    }
    body.push_str("100 200 00000000000000ff 9 0\n");
    body.push_str("300 400 0000000000000abc 19 23\n");
    body.push_str("garbage line\n");
    body.push_str("1 2 zz 3 0\n");
    body.push_str("1 2 0000000000000001 40 0\n");
    body.push_str("1 2 0000000000000001 3 5\n");
    std::fs::write(&path, body).expect("write levels");

    let levels = read_levels(&path);
    assert_eq!(levels.len(), 2);
    assert_eq!(
        levels.get(&(100, 200, 0xff)),
        Some(&Attempt {
            level: 9,
            window_log: 0
        })
    );
    assert_eq!(
        levels.get(&(300, 400, 0xabc)),
        Some(&Attempt {
            level: 19,
            window_log: 23
        })
    );
    let compacted = std::fs::read_to_string(&path).expect("read levels");
    assert_eq!(compacted.lines().count(), 2);
    assert_eq!(read_levels(&path), levels);
    let _ = std::fs::remove_dir_all(&dir); // ignore-ok: test scratch cleanup
}

#[test]
fn a_remembered_level_off_the_ladder_costs_one_attempt_and_never_changes_the_frame() {
    let payload = text(24 * 1024, 0xD4);
    let (csz, idx) =
        slot_where_level_first_fits(&payload, &payload, 2).expect("a slot only a high level fits");
    let usz = payload.len();
    let budget = prefix_budget(csz);
    let off_ladder = [1, 2, 4, 5]
        .into_iter()
        .find(|&level| {
            let len = zstd::bulk::compress(&payload, level)
                .expect("compress")
                .len();
            !fits(len, budget)
        })
        .expect("an off-ladder level that misses the slot");

    let _ = take_align_stats(); // ignore-ok: clears counters left by earlier work on this thread
    let cold = fit_frame(&payload, csz, usz, 0xFEED_0003, None).expect("cold fit");
    let cold_attempts = take_align_stats().zstd_attempts;
    assert_eq!(cold_attempts, idx as u64 + 1);

    remember_warm(
        (csz, usz, 0xFEED_0004),
        Attempt {
            level: off_ladder,
            window_log: 0,
        },
    );
    let warm = fit_frame(&payload, csz, usz, 0xFEED_0004, None).expect("warm fit");
    let warm_stats = take_align_stats();
    assert_eq!(warm_stats.zstd_attempts, cold_attempts + 1);
    assert_eq!(warm_stats.warm_hits, 0);
    assert_eq!(
        warm, cold,
        "a stale remembered level never changes the frame the ladder picks"
    );
}

#[test]
fn the_warm_level_file_keeps_only_the_newest_bounded_set() {
    let dir = std::env::temp_dir().join(format!("bullet-warm-bound-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let path = dir.join("levels.txt");
    let total = MAX_WARM + 10;
    let text: String = (0..total)
        .map(|i| format!("{} 1000 {i:016x} 3 0\n", i + 1))
        .collect();
    std::fs::write(&path, text).expect("write");
    let levels = read_levels(&path);
    assert_eq!(levels.len(), MAX_WARM);
    assert!(
        levels.contains_key(&(total, 1000, (total - 1) as u64)),
        "the newest line is kept"
    );
    assert!(
        !levels.contains_key(&(1, 1000, 0)),
        "the oldest line past the bound is dropped"
    );
    let compacted = std::fs::read_to_string(&path)
        .expect("read")
        .lines()
        .count();
    assert_eq!(compacted, MAX_WARM, "the file is compacted to the bound");
    let _ = std::fs::remove_dir_all(&dir); // ignore-ok: fixture cleanup

    let attempt = Attempt {
        level: 9,
        window_log: 0,
    };
    let mut held: std::collections::HashMap<SlotKey, Attempt> =
        (0..MAX_WARM - 1).map(|i| ((i, 1, 0), attempt)).collect();
    let known = (0, 1, 0);
    let loaded = [
        (
            known,
            Attempt {
                level: 22,
                window_log: 0,
            },
        ),
        ((usize::MAX, 1, 0), attempt),
        ((usize::MAX - 1, 1, 0), attempt),
    ]
    .into_iter()
    .collect();
    merge_bounded(&mut held, loaded);
    assert_eq!(held.len(), MAX_WARM);
    assert_eq!(
        held[&known].level, 9,
        "a level learned in this run wins over the file"
    );
}
