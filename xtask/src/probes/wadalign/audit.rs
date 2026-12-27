use super::{decoded_bin, integrity, parse_root};
use bullet_classic::generator::StandardChampion;
use bullet_classic::loading_name::{LoadingNamePick, build_loading_name_mod};
use bullet_inject::overlay_builder::plan_entries;
use bullet_inject::wadalign::borrow::scan_decoded;
use bullet_inject::wadalign::{SlotKeys, WadAlignInput, WadAlignPatch, build_patch};
use bullet_wad::CompressionType;
use bullet_wad::hash::content_checksum;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Instant;

const MAX_SKIN_NUMBER: u32 = 200;

#[derive(Default)]
struct AuditTotals {
    done_champions: usize,
    total: usize,
    clean: usize,
    with_unplaced: usize,
    with_dropped: usize,
    failed: usize,
    records: Vec<serde_json::Value>,
    digests: Vec<String>,
}

struct Options {
    with_loading_name: bool,
    stride: usize,
    digests: Option<PathBuf>,
}

fn patch_digest(alias: &str, skin: u32, patch: &WadAlignPatch) -> String {
    let mut wads: Vec<String> = patch
        .wads
        .iter()
        .map(|(path, slots)| {
            let mut written = Vec::with_capacity(slots.len() * 16);
            for slot in slots {
                written.extend_from_slice(&slot.data_offset.to_le_bytes());
                written.extend_from_slice(&content_checksum(&slot.chunk).to_le_bytes());
            }
            let name = path
                .file_name()
                .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
            format!("{name}={}:{:016x}", slots.len(), content_checksum(&written))
        })
        .collect();
    wads.sort();
    format!(
        "{alias}:{skin}\t{}\t{}",
        patch.slot_count(),
        wads.join("\t")
    )
}

fn champion_aliases(game_dir: &Path, filters: &[String]) -> Vec<String> {
    let dir = game_dir.join("DATA").join("FINAL").join("Champions");
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut aliases: Vec<String> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let alias = name.strip_suffix(".wad.client")?;
            (!alias.contains('.')).then(|| alias.to_owned())
        })
        .filter(|alias| filters.is_empty() || filters.iter().any(|f| f.eq_ignore_ascii_case(alias)))
        .collect();
    aliases.sort();
    aliases
}

fn audit_champion(
    game_dir: &Path,
    staging: &Path,
    (position, alias): (usize, &str),
    options: &Options,
) -> AuditTotals {
    let mut out = AuditTotals::default();
    let Ok(champion) = StandardChampion::open(game_dir, alias) else {
        eprintln!("[FAIL] {alias}: cannot open champion WAD");
        out.failed += 1;
        return out;
    };
    let skins: Vec<u32> = champion
        .skin_numbers(MAX_SKIN_NUMBER)
        .into_iter()
        .filter(|n| *n != 0)
        .enumerate()
        .filter(|(at, _)| (position + at) % options.stride == 0)
        .map(|(_, skin)| skin)
        .collect();
    for skin in skins {
        out.total += 1;
        let folder = match champion.build_mod(skin, None, staging) {
            Ok(f) => f,
            Err(e) => {
                out.failed += 1;
                out.records.push(serde_json::json!({
                    "champion": alias,
                    "skin": skin,
                    "error": format!("build_mod: {e}"),
                }));
                continue;
            }
        };
        let mut active_mods = vec![folder.clone()];
        if options.with_loading_name {
            let pick = LoadingNamePick {
                mod_folder: staging.join(&folder),
                alias: None,
                skin_id: 1000 + skin,
                parent_skin_id: None,
                classic_slots: Vec::new(),
            };
            if let Some(ln) = build_loading_name_mod(game_dir, staging, &[pick], &[]) {
                active_mods.push(ln);
            }
        }
        let cancel = AtomicBool::new(false);
        let planned = match plan_entries(game_dir, staging, &active_mods, &cancel) {
            Ok(p) => p,
            Err(e) => {
                out.failed += 1;
                out.records.push(serde_json::json!({
                    "champion": alias,
                    "skin": skin,
                    "error": format!("plan_entries: {e}"),
                }));
                let _ = std::fs::remove_dir_all(staging.join(&folder)); // ignore-ok: scratch cleanup
                continue;
            }
        };
        let decoded: Vec<(u64, Vec<u8>)> = planned
            .iter()
            .filter_map(|e| decoded_bin(e).map(|d| (e.path_hash, d)))
            .collect();
        let known_paths = scan_decoded(&decoded).paths;
        let inputs: Vec<WadAlignInput> = planned
            .into_iter()
            .filter_map(|entry| {
                let compression = CompressionType::from_type_byte(entry.kind).ok()?;
                let named = entry
                    .path
                    .filter(|p| !p.is_empty())
                    .or_else(|| known_paths.get(&entry.path_hash).cloned());
                Some(WadAlignInput {
                    path: named.unwrap_or_default(),
                    data: entry.data,
                    path_hash: Some(entry.path_hash),
                    wad_relpath: Some(entry.wad_relpath),
                    compression,
                    uncompressed_size: entry.uncompressed_size as usize,
                    checksum: entry.checksum,
                })
            })
            .collect();
        match build_patch(game_dir, &inputs, &SlotKeys::new(), &cancel) {
            Ok((patch, stats)) => {
                if options.digests.is_some() {
                    out.digests.push(patch_digest(alias, skin, &patch));
                }
                let integrity_errors = integrity::verify_patch_bit_for_bit(game_dir, &patch);
                let is_ok = !patch.is_empty()
                    && stats.dropped == 0
                    && stats.unplaced.is_empty()
                    && integrity_errors.is_empty();
                if is_ok {
                    out.clean += 1;
                } else {
                    if !stats.unplaced.is_empty() {
                        out.with_unplaced += 1;
                    }
                    if stats.dropped > 0 {
                        out.with_dropped += 1;
                    }
                    if patch.is_empty() || !integrity_errors.is_empty() {
                        out.failed += 1;
                    }
                    out.records.push(serde_json::json!({
                        "champion": alias,
                        "skin": skin,
                        "entries": stats.entries,
                        "slots": patch.slot_count(),
                        "dropped": stats.dropped,
                        "unplaced": stats.unplaced,
                        "integrity_errors": integrity_errors,
                    }));
                }
            }
            Err(e) => {
                out.failed += 1;
                out.records.push(serde_json::json!({
                    "champion": alias,
                    "skin": skin,
                    "error": format!("build_patch: {e}"),
                }));
            }
        }
        let _ = std::fs::remove_dir_all(staging.join(&folder)); // ignore-ok: scratch cleanup
    }
    out
}

pub(crate) fn run_wadalign_audit(args: &[String]) {
    let mut options = Options {
        with_loading_name: false,
        stride: 1,
        digests: None,
    };
    let mut cleaned = Vec::new();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--loading-name" => options.with_loading_name = true,
            "--stride" => {
                options.stride = iter.next().and_then(|n| n.parse().ok()).unwrap_or(1).max(1);
            }
            "--digests" => options.digests = iter.next().map(PathBuf::from),
            _ => cleaned.push(arg.clone()),
        }
    }
    let options = &options;
    let (game_dir, out_arg, filters) = parse_root(&cleaned);
    let aliases = champion_aliases(&game_dir, &filters);
    if aliases.is_empty() {
        eprintln!("[ERROR] No champion WADs found in {}", game_dir.display());
        std::process::exit(1);
    }

    let staging =
        std::env::temp_dir().join(format!("bullet-wadalign-audit-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&staging); // ignore-ok: clean scratch folder before audit
    std::fs::create_dir_all(&staging).expect("create staging");

    let workers = std::thread::available_parallelism()
        .map(|n| n.get().clamp(2, 6))
        .unwrap_or(4)
        .min(aliases.len().max(1));
    let started = Instant::now();
    let next_idx = AtomicUsize::new(0);
    let totals = Mutex::new(AuditTotals::default());
    let champ_count = aliases.len();

    std::thread::scope(|scope| {
        for wid in 0..workers {
            let game_dir = &game_dir;
            let staging = &staging;
            let aliases = &aliases;
            let next_idx = &next_idx;
            let totals = &totals;
            scope.spawn(move || {
                let worker_dir = staging.join(format!("w{wid}"));
                let _ = std::fs::create_dir_all(&worker_dir); // ignore-ok: per-worker scratch dir
                loop {
                    let idx = next_idx.fetch_add(1, Ordering::Relaxed);
                    let Some(alias) = aliases.get(idx) else {
                        break;
                    };
                    let part = audit_champion(game_dir, &worker_dir, (idx, alias), options);
                    if let Ok(mut guard) = totals.lock() {
                        guard.done_champions += 1;
                        guard.total += part.total;
                        guard.clean += part.clean;
                        guard.with_unplaced += part.with_unplaced;
                        guard.with_dropped += part.with_dropped;
                        guard.failed += part.failed;
                        guard.records.extend(part.records);
                        guard.digests.extend(part.digests);
                        if guard.done_champions % 15 == 0 || guard.done_champions == champ_count {
                            println!(
                                "  progress: {}/{champ_count} champions ({} skins, clean={}, unplaced={}, dropped={}, failed={})",
                                guard.done_champions,
                                guard.total,
                                guard.clean,
                                guard.with_unplaced,
                                guard.with_dropped,
                                guard.failed,
                            );
                            let _ = std::io::stdout().flush(); // ignore-ok: progress flush
                        }
                    }
                }
            });
        }
    });

    let _ = std::fs::remove_dir_all(&staging); // ignore-ok: scratch root cleanup
    let elapsed_s = started.elapsed().as_secs_f64();
    let mut final_totals = totals.into_inner().expect("audit totals mutex");
    if let Some(path) = &options.digests {
        final_totals.digests.sort();
        std::fs::write(path, final_totals.digests.join("\n")).expect("write digests");
        println!("Digests written to {}", path.display());
    }
    println!(
        "WadAlign audit complete in {elapsed_s:.1}s ({workers} threads): champions={champ_count} skins={} clean={} with_unplaced={} with_dropped={} failed={}",
        final_totals.total,
        final_totals.clean,
        final_totals.with_unplaced,
        final_totals.with_dropped,
        final_totals.failed,
    );
    for rec in final_totals.records.iter().take(20) {
        println!("  ISSUE: {rec}");
    }
    if let Some(out_path) = out_arg {
        let report = serde_json::json!({
            "champions": champ_count,
            "skins": final_totals.total,
            "clean": final_totals.clean,
            "with_unplaced": final_totals.with_unplaced,
            "with_dropped": final_totals.with_dropped,
            "failed": final_totals.failed,
            "elapsed_s": elapsed_s,
            "issues": final_totals.records,
        });
        if let Some(parent) = out_path.parent() {
            let _ = std::fs::create_dir_all(parent); // ignore-ok: best-effort output dir
        }
        let encoded = serde_json::to_vec_pretty(&report).expect("serialize audit");
        let _ = std::fs::write(&out_path, encoded); // ignore-ok: report file output
        println!("Report written to {}", PathBuf::from(&out_path).display());
    }
    if final_totals.failed > 0 || final_totals.with_dropped > 0 {
        std::process::exit(1);
    }
}
