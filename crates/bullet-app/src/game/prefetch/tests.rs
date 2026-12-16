use super::budget::{
    MAX_BUDGET_BYTES, MIN_BUDGET_BYTES, PrefetchEntry, budget_bytes, reserve_gb,
    reverse_for_standby_fifo, select_within_budget,
};
use super::{PrefetchTarget, plan_files, warm_entries};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::time::UNIX_EPOCH;

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let dir = std::env::temp_dir().join(format!(
        "bullet_prefetch_{tag}_{}_{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

#[test]
fn budget_reserves_scale_with_total_ram_and_respect_floor_and_cap() {
    assert_eq!(reserve_gb(8.0), 3.5);
    assert_eq!(reserve_gb(16.0), 4.5);
    assert_eq!(reserve_gb(32.0), 6.0);

    assert_eq!(budget_bytes(8.0, 3.0), 0);
    assert!(budget_bytes(16.0, 10.0) >= MIN_BUDGET_BYTES);
    assert_eq!(budget_bytes(64.0, 48.0), MAX_BUDGET_BYTES);
}

#[test]
fn select_within_budget_keeps_priority_prefix_and_reverses_for_fifo() {
    let entries = vec![
        PrefetchEntry {
            path: PathBuf::from("shaders.wad.client"),
            size: 40 * 1024 * 1024,
        },
        PrefetchEntry {
            path: PathBuf::from("map11.wad.client"),
            size: 40 * 1024 * 1024,
        },
        PrefetchEntry {
            path: PathBuf::from("global.wad.client"),
            size: 100 * 1024 * 1024,
        },
    ];
    let selected = select_within_budget(entries, 90 * 1024 * 1024);
    assert_eq!(selected.len(), 2);
    assert_eq!(selected[0].path, PathBuf::from("shaders.wad.client"));
    assert_eq!(selected[1].path, PathBuf::from("map11.wad.client"));

    let ordered = reverse_for_standby_fifo(selected);
    assert_eq!(ordered[0].path, PathBuf::from("map11.wad.client"));
    assert_eq!(ordered[1].path, PathBuf::from("shaders.wad.client"));
}

#[test]
fn plan_files_orders_shaders_exe_bootstrap_map_global_then_champion() {
    let root = temp_dir("order");
    let final_dir = root.join("DATA").join("FINAL");
    std::fs::create_dir_all(final_dir.join("Maps").join("Shipping")).expect("mkdir maps");
    std::fs::create_dir_all(final_dir.join("Champions")).expect("mkdir champs");
    std::fs::write(final_dir.join("Shaders.wad.client"), vec![1u8; 64]).expect("write shaders");
    std::fs::write(root.join("League of Legends.exe"), vec![2u8; 64]).expect("write exe");
    std::fs::write(
        final_dir.join("Bootstrap.windows.wad.client"),
        vec![3u8; 64],
    )
    .expect("write bootstrap");
    std::fs::write(
        final_dir
            .join("Maps")
            .join("Shipping")
            .join("Map12.wad.client"),
        vec![4u8; 64],
    )
    .expect("write map12");
    std::fs::write(final_dir.join("Global.wad.client"), vec![5u8; 64]).expect("write global");
    std::fs::write(
        final_dir.join("Champions").join("Viego.wad.client"),
        vec![6u8; 64],
    )
    .expect("write viego");

    let planned = plan_files(
        &root,
        &PrefetchTarget {
            map_id: Some(12),
            champion_alias: Some("Viego".to_owned()),
        },
    );
    let names: Vec<String> = planned
        .iter()
        .filter_map(|e| {
            e.path
                .file_name()
                .and_then(|n| n.to_str())
                .map(str::to_owned)
        })
        .collect();
    assert_eq!(
        names,
        vec![
            "Shaders.wad.client",
            "League of Legends.exe",
            "Bootstrap.windows.wad.client",
            "Map12.wad.client",
            "Global.wad.client",
            "Viego.wad.client",
        ]
    );
    let _ = std::fs::remove_dir_all(&root); // ignore-ok: best-effort test temp cleanup
}

#[test]
fn warm_entries_reads_bytes_and_stops_immediately_when_cancelled() {
    let root = temp_dir("warm");
    let f1 = root.join("a.bin");
    let f2 = root.join("b.bin");
    std::fs::write(&f1, vec![0xAA; 128 * 1024]).expect("write f1");
    std::fs::write(&f2, vec![0xBB; 128 * 1024]).expect("write f2");
    let entries = vec![
        PrefetchEntry {
            path: f1,
            size: 128 * 1024,
        },
        PrefetchEntry {
            path: f2,
            size: 128 * 1024,
        },
    ];

    let ok = warm_entries(&entries, 64 * 1024, &AtomicBool::new(false));
    assert!(!ok.cancelled);
    assert_eq!(ok.files, 2);
    assert_eq!(ok.bytes, 256 * 1024);

    let cancelled = warm_entries(&entries, 64 * 1024, &AtomicBool::new(true));
    assert!(cancelled.cancelled);
    assert_eq!(cancelled.files, 0);
    assert_eq!(cancelled.bytes, 0);

    let _ = std::fs::remove_dir_all(&root); // ignore-ok: best-effort test temp cleanup
}

#[test]
fn warm_entries_counts_files_that_could_not_be_opened() {
    let root = temp_dir("warm_missing");
    let present = root.join("a.bin");
    std::fs::write(&present, vec![0xAA; 1024]).expect("write present");
    let entries = vec![
        PrefetchEntry {
            path: present,
            size: 1024,
        },
        PrefetchEntry {
            path: root.join("missing.bin"),
            size: 1024,
        },
    ];

    let report = warm_entries(&entries, 64 * 1024, &AtomicBool::new(false));
    assert_eq!(report.files, 1);
    assert_eq!(report.failed_files, 1);

    let _ = std::fs::remove_dir_all(&root); // ignore-ok: best-effort test temp cleanup
}
