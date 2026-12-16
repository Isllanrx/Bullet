use super::*;

#[test]
fn a_plan_run_counts_failures_once_each_and_starts_clean() {
    begin();
    record(|s| s.slot_tries += 3);
    assert!(failed(Failure::GuardRead));
    assert!(!failed(Failure::GuardRead));
    assert!(aligned(Err(AlignError::DecodeMismatch)).is_none());
    assert!(aligned(Ok(vec![1])).is_some());
    let mut clock = Clock::start();
    clock.lap(Step::Pool);

    let stats = finish();
    assert_eq!(stats.slot_tries, 3);
    assert_eq!(stats.failures(Failure::GuardRead), 2);
    assert_eq!(stats.failures(Failure::AlignHash), 1);
    assert_eq!(stats.failures(Failure::AlignSize), 0);

    begin();
    let fresh = finish();
    assert_eq!(fresh.slot_tries, 0);
    assert_eq!(fresh.failures(Failure::GuardRead), 0);
}

#[test]
fn an_undecodable_payload_is_counted_as_a_decode_and_a_failure() {
    begin();
    assert!(decode_payload(b"not zstd").is_none());
    let stats = finish();
    assert_eq!(stats.payload_decodes, 1);
    assert_eq!(stats.failures(Failure::PayloadDecode), 1);
}

fn cost_entry(path: &str) -> ModEntry {
    ModEntry {
        path: path.to_owned(),
        hash: 1,
        game_wad: None,
        data: Vec::new(),
        compression: bullet_wad::wad::CompressionType::Raw,
        uncompressed_size: 10,
        checksum: 0,
    }
}

#[test]
fn own_costs_keep_the_five_slowest_entries_slowest_first() {
    begin();
    for spent in [3u64, 40, 7, 12, 90, 1, 25] {
        own_cost(
            &cost_entry(&format!("e{spent}")),
            peek_align_stats(),
            Duration::from_millis(spent),
        );
    }
    let stats = finish();
    let kept: Vec<u64> = stats.top_own.iter().map(|c| c.ms).collect();
    assert_eq!(kept, vec![90, 40, 25, 12, 7]);
    assert!(
        stats
            .top_own_line()
            .starts_with("e90 10B a=0 90ms; e40 10B")
    );
}
