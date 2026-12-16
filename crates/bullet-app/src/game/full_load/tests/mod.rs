mod plan;
mod reader;
mod requests;

use super::policy::*;
use super::recent::RecentPlay;
use bullet_platform::disk::DiskKind;

const GIB: u64 = 1024 * MIB;

fn gib(value: f64) -> u64 {
    (value * GIB as f64) as u64
}

fn entry(rel: &str, size: u64, toc_only: bool) -> super::plan::PlanEntry {
    super::plan::PlanEntry {
        rel: rel.to_owned(),
        size,
        toc_only,
    }
}

#[test]
fn budget_follows_the_machine_examples() {
    let eco = budget_bytes(gib(7.9), gib(4.5));
    assert!((gib(0.99)..=gib(1.01)).contains(&eco), "8 GB: {eco}");
    let mid = budget_bytes(gib(15.9), gib(11.0));
    assert!((gib(6.49)..=gib(6.51)).contains(&mid), "16 GB: {mid}");
    let big = budget_bytes(gib(31.9), gib(26.0));
    assert_eq!(big, gib(31.9) / 2, "32 GB is capped at half of the total");
}

#[test]
fn budget_is_zero_below_the_minimum_and_never_above_half() {
    assert_eq!(budget_bytes(gib(8.0), gib(3.6)), 0);
    assert_eq!(budget_bytes(gib(8.0), gib(3.0)), 0);
    assert_eq!(budget_bytes(0, 0), 0);
    assert_eq!(budget_bytes(gib(64.0), gib(60.0)), gib(32.0));
    assert_eq!(reserve_bytes(gib(16.0)), gib(4.5));
}

#[test]
fn greedy_selection_keeps_order_skips_what_does_not_fit_and_continues() {
    let picked = select_greedy(
        vec![
            entry("a", 300 * MIB, false),
            entry("big", 900 * MIB, false),
            entry("b", 200 * MIB, false),
            entry("a", 300 * MIB, true),
            entry("big", 900 * MIB, true),
            entry("empty", 0, false),
        ],
        600 * MIB,
    );
    let names: Vec<(&str, bool)> = picked
        .iter()
        .map(|e| (e.rel.as_str(), e.toc_only))
        .collect();
    assert_eq!(names, [("a", false), ("b", false), ("big", true)]);
}

#[test]
fn reading_stops_at_the_budget_or_when_memory_runs_short() {
    assert_eq!(should_stop(10, 10, Some(GIB), 0), Some(Stop::Budget));
    assert_eq!(should_stop(5, 10, Some(MIB), GIB), Some(Stop::Memory));
    assert_eq!(should_stop(5, 10, Some(2 * GIB), GIB), None);
    assert_eq!(should_stop(5, 10, None, GIB), None);
}

#[test]
fn progress_and_eta_handle_zero_and_partial_values() {
    assert_eq!(percent(0, 0), 0);
    assert_eq!(percent(0, 100), 0);
    assert_eq!(percent(50, 200), 25);
    assert_eq!(percent(300, 200), 100);
    assert_eq!(eta_secs(0, 100, 1000), None);
    assert_eq!(eta_secs(50, 100, 0), None);
    assert_eq!(eta_secs(100, 100, 5000), None);
    assert_eq!(eta_secs(25, 100, 1000), Some(3));
    assert_eq!(eta_secs(10 * MIB, 11 * MIB, 1500), Some(1));
    assert_eq!(mib_per_s(0, 0), 0);
    assert_eq!(mib_per_s(84 * MIB, 2000), 42);
}

#[test]
fn the_guard_covers_every_row_of_the_decision_table() {
    let run = Guard {
        game_dir_known: true,
        disk: DiskKind::Rotational,
        league_running: false,
        budget: GIB,
    };
    assert_eq!(decide(&run), Decision::Run { budget: GIB });
    let unknown_disk = Guard {
        disk: DiskKind::Unknown,
        ..run
    };
    assert_eq!(decide(&unknown_disk), Decision::Run { budget: GIB });
    let rows = [
        (
            Guard {
                game_dir_known: false,
                ..run
            },
            Outcome::Skipped,
            Reason::GameDirUnknown,
        ),
        (
            Guard {
                disk: DiskKind::SolidState,
                ..run
            },
            Outcome::NotNeeded,
            Reason::Ssd,
        ),
        (
            Guard {
                league_running: true,
                ..run
            },
            Outcome::Skipped,
            Reason::LeagueOpen,
        ),
        (
            Guard {
                budget: MIN_BUDGET_BYTES - 1,
                ..run
            },
            Outcome::Skipped,
            Reason::Memory,
        ),
    ];
    for (guard, outcome, reason) in rows {
        assert_eq!(decide(&guard), Decision::Stop(outcome, reason), "{guard:?}");
    }
}

#[test]
fn only_user_visible_endings_raise_a_notice() {
    assert_eq!(
        notice_for(Outcome::Aborted, Reason::LeagueOpened),
        Some(Notice::LeagueOpened)
    );
    assert_eq!(
        notice_for(Outcome::Skipped, Reason::LeagueOpen),
        Some(Notice::LeagueOpen)
    );
    assert_eq!(
        notice_for(Outcome::Skipped, Reason::Memory),
        Some(Notice::Memory)
    );
    assert_eq!(
        notice_for(Outcome::Skipped, Reason::User),
        Some(Notice::Skipped)
    );
    for (outcome, reason) in [
        (Outcome::NotNeeded, Reason::Ssd),
        (Outcome::Skipped, Reason::GameDirUnknown),
        (Outcome::Aborted, Reason::Shutdown),
        (Outcome::Done, Reason::None),
        (Outcome::Partial, Reason::Memory),
    ] {
        assert_eq!(notice_for(outcome, reason), None, "{outcome:?} {reason:?}");
    }
    let text = bullet_platform::i18n::Language::English.text();
    assert_eq!(
        super::notice_body(text, Notice::LeagueOpened),
        text.full_loading_aborted_body
    );
}

#[test]
fn recent_play_keeps_the_three_latest_distinct_champions() {
    let mut recent = RecentPlay::default();
    assert!(recent.record(Some(12), Some(1)));
    assert!(recent.record(None, Some(2)));
    assert!(recent.record(Some(11), Some(3)));
    assert!(recent.record(None, Some(1)));
    assert!(recent.record(None, Some(4)));
    assert_eq!(recent.champions, [4, 1, 3]);
    assert_eq!(recent.map_id, Some(11));
    assert!(
        !recent.record(None, Some(4)),
        "same champion again is no change"
    );
    assert!(!recent.record(None, Some(0)));
}

#[test]
fn recent_play_survives_a_restart() {
    let dir = std::env::temp_dir().join(format!("bullet_recent_play_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir); // ignore-ok: fixture may not exist yet
    std::fs::create_dir_all(&dir).expect("scratch dir");
    assert_eq!(super::recent::load(&dir), RecentPlay::default());
    let recent = RecentPlay {
        map_id: Some(12),
        champions: vec![103, 266],
    };
    super::recent::save(&dir, &recent);
    assert_eq!(super::recent::load(&dir), recent);
    let _ = std::fs::remove_dir_all(&dir); // ignore-ok: fixture cleanup
}

#[test]
fn covered_files_are_dropped_from_the_champion_select_prefetch() {
    let root = std::path::PathBuf::from(format!("Z:\\fl_cover_{}", std::process::id()));
    let map = root.join("Map11.wad.client");
    let champion = root.join("Ahri.wad.client");
    super::mark_covered([(map.clone(), 2_390 * MIB)]);
    assert!(super::covered(&root.join("map11.WAD.client"), 2_390 * MIB));
    assert!(
        !super::covered(&map, 2_391 * MIB),
        "a patched file is not covered"
    );
    let left = crate::prefetch::uncovered(vec![
        crate::prefetch::budget::PrefetchEntry {
            path: map,
            size: 2_390 * MIB,
        },
        crate::prefetch::budget::PrefetchEntry {
            path: champion.clone(),
            size: 93 * MIB,
        },
    ]);
    let kept = crate::prefetch::budget::select_within_budget(
        left,
        crate::prefetch::budget::MAX_BUDGET_BYTES,
    );
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].path, champion);
}

#[test]
fn the_gate_opens_when_its_guard_ends() {
    let token = tokio_util::sync::CancellationToken::new();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    {
        let _guard = super::GateGuard::close();
        assert!(super::is_closed());
    }
    assert!(!super::is_closed());
    runtime.block_on(async {
        tokio::time::timeout(std::time::Duration::from_secs(1), super::wait_open(&token))
            .await
            .expect("an open gate does not block");
    });
}

#[test]
fn coverage_lasts_twenty_minutes_and_ends_with_the_match() {
    let at = std::time::Instant::now();
    let map = std::path::Path::new("C:\\Riot Games\\Game\\DATA\\FINAL\\Maps\\Map11.wad.client");
    let mut coverage = super::Coverage::default();
    coverage.mark(map, 7, at);
    let minutes = |m: u64| at + std::time::Duration::from_secs(m * 60);
    assert!(coverage.covers(map, 7, minutes(19)));
    assert!(!coverage.covers(map, 7, minutes(20)), "coverage expires");
    assert!(
        !coverage.covers(map, 8, minutes(1)),
        "a changed file is not covered"
    );
    coverage.0.clear();
    assert!(
        !coverage.covers(map, 7, minutes(1)),
        "a finished match forgets it"
    );
}

#[test]
fn the_ssd_answer_is_kept_per_game_folder() {
    let slot = std::sync::Mutex::new(None);
    let probes = std::cell::Cell::new(0);
    let probe = |_: &std::path::Path| {
        probes.set(probes.get() + 1);
        true
    };
    let first = std::path::Path::new("C:\\Games\\League");
    let second = std::path::Path::new("D:\\Games\\League");
    assert!(super::cached_on_ssd(&slot, first, probe));
    assert!(super::cached_on_ssd(&slot, first, probe));
    assert_eq!(probes.get(), 1, "the same folder is probed once");
    assert!(super::cached_on_ssd(&slot, second, probe));
    assert_eq!(probes.get(), 2, "a new folder is probed again");
    assert!(!super::cached_on_ssd(
        &slot,
        std::path::Path::new(""),
        probe
    ));
}

#[test]
fn an_unreadable_process_list_counts_as_league_running() {
    assert!(super::league_seen::<(), _>(Err("access denied")));
    assert!(super::league_seen::<u32, &str>(Ok(Some(1))));
    assert!(!super::league_seen::<u32, &str>(Ok(None)));
}
