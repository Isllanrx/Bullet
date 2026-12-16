pub mod audit;
pub mod integrity;

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use bullet_classic::generator::StandardChampion;
use bullet_classic::loading_name::{LoadingNamePick, build_loading_name_mod};
use bullet_inject::overlay_builder::{OverlayEntry, plan_entries};
use bullet_inject::wadalign::borrow::{
    client_locales, discover_bank_donors, discover_font_donors, scan_decoded,
};
use bullet_inject::wadalign::{WadAlignInput, build_patch_with_stats, host_index};
use bullet_wad::CompressionType;

pub(super) fn parse_root(args: &[String]) -> (PathBuf, Option<PathBuf>, Vec<String>) {
    let mut root = None;
    let mut out = None;
    let mut rest = Vec::new();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--root" => root = iter.next().map(PathBuf::from),
            "--out" => out = iter.next().map(PathBuf::from),
            _ => rest.push(arg.clone()),
        }
    }
    let game = root.unwrap_or_else(|| crate::game_dir().expect("game dir"));
    let game = bullet_platform::paths::normalize_game_dir(&game).unwrap_or(game);
    (game, out, rest)
}

fn default_index_dir(game_dir: &Path) -> PathBuf {
    let exe = bullet_platform::game_version::game_exe(game_dir);
    let build = bullet_platform::game_version::read_time_date_stamp(&exe)
        .map(|stamp| stamp.to_string())
        .unwrap_or_else(|_| "unknown".to_owned());
    let fast_cache = PathBuf::from(r"F:\caches");
    if fast_cache.is_dir() {
        return fast_cache.join("bullet-game-index").join(build);
    }
    crate::bullet_data_dir()
        .join("cache")
        .join("game-index")
        .join(build)
}

pub(crate) fn run_game_index(args: &[String]) {
    let (game_dir, out_arg, _) = parse_root(args);
    let out_dir = out_arg.unwrap_or_else(|| default_index_dir(&game_dir));
    let started = Instant::now();

    let locales = client_locales(&game_dir);
    let hosts = match host_index::build_for(&game_dir, &HashSet::new()) {
        Ok(h) => h,
        Err(e) => {
            eprintln!("[ERROR] host_index::build_for failed: {e}");
            std::process::exit(1);
        }
    };
    let font_donors = discover_font_donors(&game_dir, &hosts);
    let mut font_rows: Vec<serde_json::Value> = Vec::new();
    if let Some(ui_slots) = hosts.get("ui") {
        for slot in ui_slots {
            if let Some(path) = font_donors.get(&slot.path_hash) {
                font_rows.push(serde_json::json!({
                    "path": path,
                    "usz": slot.spec.usz,
                    "csz": slot.spec.csz,
                    "offset": slot.data_offset,
                }));
            }
        }
    }
    font_rows.sort_by(|a, b| {
        b["usz"]
            .as_u64()
            .unwrap_or(0)
            .cmp(&a["usz"].as_u64().unwrap_or(0))
    });

    let mut wad_counts: BTreeMap<String, usize> = BTreeMap::new();
    for (mount, slots) in &hosts {
        wad_counts.insert(mount.clone(), slots.len());
    }

    let bank_donors =
        discover_bank_donors(&hosts, &HashSet::new(), &HashSet::new(), &HashSet::new());

    let summary = serde_json::json!({
        "game_dir": game_dir.display().to_string(),
        "elapsed_ms": started.elapsed().as_millis(),
        "locales": locales.iter().collect::<Vec<_>>(),
        "indexed_wads": wad_counts,
        "font_donors_count": font_rows.len(),
        "font_donors": font_rows,
        "map_bank_donors_count": bank_donors.len(),
        "map_bank_donors": bank_donors.iter().map(|b| serde_json::json!({
            "path": b.path,
            "kind": format!("{:?}", b.kind),
            "compression": format!("{:?}", b.spec.kind),
            "usz": b.spec.usz,
            "csz": b.spec.csz,
            "tier": b.tier,
        })).collect::<Vec<_>>(),
    });

    if let Err(e) = std::fs::create_dir_all(&out_dir) {
        eprintln!("[ERROR] cannot create {}: {e}", out_dir.display());
        std::process::exit(1);
    }
    let out_file = out_dir.join("summary.json");
    let encoded = serde_json::to_vec_pretty(&summary).expect("serialize summary");
    if let Err(e) = std::fs::write(&out_file, encoded) {
        eprintln!("[ERROR] cannot write {}: {e}", out_file.display());
        std::process::exit(1);
    }

    println!(
        "Game index written to {} ({} ms)",
        out_file.display(),
        started.elapsed().as_millis()
    );
    println!("  Locales: {:?}", locales);
    println!("  Indexed lender WADs: {:?}", wad_counts);
    println!("  Dynamic font donors (ux/fonts): {}", font_rows.len());
    for row in font_rows.iter().take(6) {
        println!(
            "    font usz={} csz={} {}",
            row["usz"], row["csz"], row["path"]
        );
    }
    println!("  Map bank donors: {}", bank_donors.len());
}

pub(super) fn decoded_bin(entry: &OverlayEntry) -> Option<Vec<u8>> {
    match CompressionType::from_type_byte(entry.kind) {
        Ok(CompressionType::Raw) => Some(entry.data.clone()),
        Ok(CompressionType::Zstd) => {
            bullet_wad::writer::decode_zstd_bounded(&entry.data, entry.uncompressed_size)
        }
        _ => None,
    }
}

pub(crate) fn run_wadalign_probe(args: &[String]) {
    let (game_dir, _, rest) = parse_root(args);
    let mut repeat = 1usize;
    let mut warm = false;
    let mut specs = Vec::new();
    let mut iter = rest.into_iter();
    while let Some(arg) = iter.next() {
        if arg == "--warm" {
            warm = true;
        } else if arg == "--repeat" {
            repeat = iter.next().and_then(|n| n.parse().ok()).unwrap_or(1).max(1);
        } else if arg == "--cache" {
            if let Some(dir) = iter.next() {
                bullet_wad::align::set_large_chunk_cache_dir(Path::new(&dir));
            }
        } else {
            specs.push(arg);
        }
    }
    let specs = if specs.is_empty() {
        vec![
            "Viego:43".to_owned(),
            "Lux:7".to_owned(),
            "Twitch:45".to_owned(),
            "Zed:13".to_owned(),
            "Malzahar:7".to_owned(),
        ]
    } else {
        specs
    };

    let staging =
        std::env::temp_dir().join(format!("bullet-wadalign-probe-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&staging); // ignore-ok: clean scratch folder before probe
    std::fs::create_dir_all(&staging).expect("create staging dir");

    let mut failures = 0usize;
    for spec in &specs {
        let Some((alias, skin_str)) = spec.split_once(':') else {
            eprintln!("[ERROR] expected Alias:Skin, got '{spec}'");
            failures += 1;
            continue;
        };
        let Ok(skin) = skin_str.parse::<u32>() else {
            eprintln!("[ERROR] invalid skin number in '{spec}'");
            failures += 1;
            continue;
        };
        let t0 = Instant::now();
        let champion = match StandardChampion::open(&game_dir, alias) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("[FAIL] {spec}: open failed: {e}");
                failures += 1;
                continue;
            }
        };
        let folder = match champion.build_mod(skin, None, &staging) {
            Ok(f) => f,
            Err(e) => {
                eprintln!("[FAIL] {spec}: build_mod failed: {e}");
                failures += 1;
                continue;
            }
        };
        let gen_ms = t0.elapsed().as_millis();
        let mut active_mods = vec![folder.clone()];
        let pick = LoadingNamePick {
            mod_folder: staging.join(&folder),
            skin_id: 1000 + skin,
            parent_skin_id: None,
            classic_slots: Vec::new(),
        };
        let has_loading_name = build_loading_name_mod(&game_dir, &staging, &[pick], &[])
            .map(|ln| {
                active_mods.push(ln);
                true
            })
            .unwrap_or(false);

        let t1 = Instant::now();
        let cancel = AtomicBool::new(false);
        let planned = match plan_entries(&game_dir, &staging, &active_mods, &cancel) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("[FAIL] {spec}: plan_entries failed: {e}");
                failures += 1;
                continue;
            }
        };
        let plan_ms = t1.elapsed().as_millis();

        let decoded: Vec<(u64, Vec<u8>)> = planned
            .iter()
            .filter_map(|e| decoded_bin(e).map(|d| (e.path_hash, d)))
            .collect();
        let known_paths = scan_decoded(&decoded).paths;
        let mut inputs = Vec::with_capacity(planned.len());
        let mut unnamed = 0usize;
        for entry in planned {
            let compression = CompressionType::from_type_byte(entry.kind).expect("kind");
            let named = entry
                .path
                .filter(|p| !p.is_empty())
                .or_else(|| known_paths.get(&entry.path_hash).cloned());
            if named.is_none() {
                unnamed += 1;
            }
            inputs.push(WadAlignInput {
                path: named.unwrap_or_default(),
                data: entry.data,
                path_hash: Some(entry.path_hash),
                wad_relpath: Some(entry.wad_relpath),
                compression,
                uncompressed_size: entry.uncompressed_size as usize,
                checksum: entry.checksum,
            });
        }

        if warm {
            let started = Instant::now();
            let warmed = bullet_inject::provider::on_disk::warm::warm_blocking(
                &game_dir,
                &staging,
                &active_mods,
                &cancel,
            );
            println!("  [warm] {}ms {warmed:?}", started.elapsed().as_millis());
        }
        for round in 1..repeat {
            let (_, timing) = timed_build(&game_dir, &inputs, &cancel);
            println!("  [round {round}] {timing}");
        }
        let t2 = Instant::now();
        let (built, timing) = timed_build(&game_dir, &inputs, &cancel);
        println!("  [round {repeat}] {timing}");
        match built {
            Ok((patch, stats)) => {
                let build_ms = t2.elapsed().as_millis();
                let integrity_errors = integrity::verify_patch_bit_for_bit(&game_dir, &patch);
                let bytes: usize = patch.wads.values().flatten().map(|s| s.chunk.len()).sum();
                let touched: Vec<String> = patch
                    .wads
                    .iter()
                    .map(|(w, s)| {
                        format!(
                            "{}:{}",
                            w.file_name().and_then(|n| n.to_str()).unwrap_or("?"),
                            s.len()
                        )
                    })
                    .collect();
                println!(
                    "[OK] {spec}: gen={gen_ms}ms plan={plan_ms}ms build={build_ms}ms ln={has_loading_name} entries={} unnamed={unnamed} own={} borrowed={} redirects={} dropped={} unplaced={} integrity_err={} slots={} wads={} bytes={bytes} touched={touched:?}",
                    stats.entries,
                    stats.own,
                    stats.borrowed,
                    stats.redirects,
                    stats.dropped,
                    stats.unplaced.len(),
                    integrity_errors.len(),
                    patch.slot_count(),
                    patch.wads.len()
                );
                if !stats.unplaced.is_empty() {
                    println!("  UNPLACED: {:?}", stats.unplaced);
                }
                println!(
                    "  BANKS off_map={:?} shared_ids={:?}",
                    stats.bank_risks.off_map, stats.bank_risks.shared_ids
                );
                if !integrity_errors.is_empty() {
                    println!("  INTEGRITY_ERRORS: {:?}", integrity_errors);
                    failures += 1;
                }
                if patch.is_empty() || stats.dropped > 0 {
                    eprintln!(
                        "[FAIL] {spec}: empty={} dropped={}",
                        patch.is_empty(),
                        stats.dropped
                    );
                    failures += 1;
                }
            }
            Err(e) => {
                eprintln!("[FAIL] {spec}: build_patch failed: {e}");
                failures += 1;
            }
        }
        let _ = std::fs::remove_dir_all(staging.join(&folder)); // ignore-ok: probe scratch cleanup
    }

    let _ = std::fs::remove_dir_all(&staging); // ignore-ok: probe root cleanup
    if failures > 0 {
        std::process::exit(1);
    }
}

fn timed_build(
    game_dir: &Path,
    inputs: &[WadAlignInput],
    cancel: &AtomicBool,
) -> (
    Result<
        (
            bullet_inject::wadalign::WadAlignPatch,
            bullet_inject::wadalign::PatchStats,
        ),
        bullet_inject::error::InjectError,
    >,
    String,
) {
    let started = Instant::now();
    bullet_inject::wadalign::stats::begin();
    let built = build_patch_with_stats(game_dir, inputs, cancel);
    let s = bullet_inject::wadalign::stats::finish();
    let own_ms = s.step_ms(bullet_inject::wadalign::stats::Step::Own);
    let timing = format!(
        "total={}ms own={own_ms}ms compress={}ms solve={}ms verify={}ms zstd={} ldm={} mem_hits={} disk_hits={} misses={} warm_hits={} top_own=[{}]",
        started.elapsed().as_millis(),
        s.align.compress.as_millis(),
        s.align.solve.as_millis(),
        s.align.verify.as_millis(),
        s.align.zstd_attempts,
        s.align.ldm_attempts,
        s.align.mem_hits,
        s.align.disk_hits,
        s.align.misses,
        s.align.warm_hits,
        s.top_own_line()
    );
    (built, timing)
}
