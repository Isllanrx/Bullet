use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use bullet_inject::overlay_builder::plan_entries;
use bullet_inject::wadalign::borrow::scan_decoded;
use bullet_inject::wadalign::stats::{Failure, Step};
use bullet_inject::wadalign::{
    SlotKeys, WadAlignInput, WadAlignPatch, build_patch_with_stats, kept,
};
use bullet_wad::CompressionType;

use super::{decoded_bin, integrity};

const STEPS: [Step; 12] = [
    Step::Decode,
    Step::HostIndex,
    Step::Own,
    Step::Carriers,
    Step::Refs,
    Step::Pool,
    Step::Borrow,
    Step::Rewrite,
    Step::Skin0,
    Step::Bins,
    Step::Downscale,
    Step::WritePlan,
];

pub(super) struct Run {
    pub repeat: usize,
    pub warm: bool,
    pub kept: Option<PathBuf>,
}

pub(super) fn measure(
    game_dir: &Path,
    mods_dir: &Path,
    mods: &[String],
    label: &str,
    run: &Run,
) -> usize {
    let t1 = Instant::now();
    let cancel = AtomicBool::new(false);
    let planned = match plan_entries(game_dir, mods_dir, mods, &cancel) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("[FAIL] {label}: plan_entries failed: {e}");
            return 1;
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

    if run.warm {
        let started = Instant::now();
        let warmed = bullet_inject::provider::on_disk::warm::warm_blocking(
            game_dir, mods_dir, mods, &cancel,
        );
        println!("  [warm] {}ms {warmed:?}", started.elapsed().as_millis());
    }
    for round in 1..run.repeat {
        let (_, timing) = timed_build(game_dir, &inputs, &cancel);
        println!("  [round {round}] {timing}");
    }
    let mut failures = 0usize;
    let t2 = Instant::now();
    let (built, timing) = timed_build(game_dir, &inputs, &cancel);
    println!("  [round {}] {timing}", run.repeat);
    match built {
        Ok((patch, stats)) => {
            let build_ms = t2.elapsed().as_millis();
            let integrity_errors = integrity::verify_patch_bit_for_bit(game_dir, &patch);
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
                "[OK] {label} plan={plan_ms}ms build={build_ms}ms entries={} unnamed={unnamed} own={} borrowed={} redirects={} dropped={} unplaced={} unreferenced={} integrity_err={} slots={} wads={} bytes={bytes} touched={touched:?}",
                stats.entries,
                stats.own,
                stats.borrowed,
                stats.redirects,
                stats.dropped,
                stats.unplaced.len(),
                stats.unreferenced.len(),
                integrity_errors.len(),
                patch.slot_count(),
                patch.wads.len()
            );
            if !stats.unplaced.is_empty() {
                println!("  UNPLACED: {:?}", stats.unplaced);
            }
            if !stats.unreferenced.is_empty() {
                println!("  UNREFERENCED: {:?}", stats.unreferenced);
            }
            println!(
                "  BANKS off_map={:?} shared_ids={:?}",
                stats.bank_risks.off_map, stats.bank_risks.shared_ids
            );
            if !integrity_errors.is_empty() {
                println!("  INTEGRITY_ERRORS: {:?}", integrity_errors);
                failures += 1;
            }
            if let Some(dir) = &run.kept
                && !kept_round_trip(dir, game_dir, mods_dir, mods, &patch)
            {
                failures += 1;
            }
            if patch.is_empty() || stats.dropped > 0 {
                eprintln!(
                    "[FAIL] {label}: empty={} dropped={}",
                    patch.is_empty(),
                    stats.dropped
                );
                failures += 1;
            }
        }
        Err(e) => {
            eprintln!("[FAIL] {label}: build_patch failed: {e}");
            failures += 1;
        }
    }
    failures
}

fn kept_round_trip(
    dir: &Path,
    game_dir: &Path,
    mods_dir: &Path,
    mods: &[String],
    patch: &WadAlignPatch,
) -> bool {
    let started = Instant::now();
    let key = kept::plan_key(game_dir, mods_dir, mods, &|| false);
    let key_ms = started.elapsed().as_millis();
    let started = Instant::now();
    let again = kept::plan_key(game_dir, mods_dir, mods, &|| false);
    let again_ms = started.elapsed().as_millis();
    let Some(key) = key.filter(|_| key == again) else {
        eprintln!("[FAIL] kept: the plan key is missing or changed between two reads");
        return false;
    };
    kept::forget(dir, key);
    let started = Instant::now();
    let stored = kept::store(dir, key, patch);
    let store_ms = started.elapsed().as_millis();
    let started = Instant::now();
    let loaded = kept::load(dir, key, game_dir);
    let load_ms = started.elapsed().as_millis();
    let same = loaded.is_some_and(|read| {
        read.key == patch.key
            && read.wads.len() == patch.wads.len()
            && read.wads.iter().all(|(wad, slots)| {
                patch.wads.get(wad).is_some_and(|other| {
                    slots.len() == other.len()
                        && slots.iter().zip(other).all(|(a, b)| {
                            (a.data_offset, a.checksum) == (b.data_offset, b.checksum)
                                && (&a.chunk, &a.original) == (&b.chunk, &b.original)
                                && (&a.lead, &a.tail) == (&b.lead, &b.tail)
                        })
                })
            })
    });
    println!(
        "  [kept] key={key_ms}ms key_again={again_ms}ms store={store_ms}ms {stored:?} load={load_ms}ms same={same}"
    );
    same
}

fn timed_build(
    game_dir: &Path,
    inputs: &[WadAlignInput],
    cancel: &AtomicBool,
) -> (
    Result<(WadAlignPatch, bullet_inject::wadalign::PatchStats), bullet_inject::error::InjectError>,
    String,
) {
    let started = Instant::now();
    bullet_inject::wadalign::stats::begin();
    let built = build_patch_with_stats(game_dir, inputs, &SlotKeys::new(), cancel);
    let s = bullet_inject::wadalign::stats::finish();
    let steps: Vec<String> = STEPS
        .iter()
        .map(|step| format!("{step:?}={}", s.step_ms(*step)))
        .collect();
    let timing = format!(
        "total={}ms steps_ms={steps:?} guard_reads={} payload_decodes={} payload_decode={}ms slot_tries={} slot_rejects={} overflow={} carrier_bins={} carrier_reads={} carrier_reduced={} carrier_lost={:?} donors={} banks={} borrowed={} skipped={} no_fitting_slot={} pool_full={} static_left={} loot={}/{} map_misfits={:?} too_large={} compress={}ms solve={}ms verify={}ms zstd={} ldm={} mem_hits={} disk_hits={} misses={} warm_hits={} top_own=[{}]",
        started.elapsed().as_millis(),
        s.guard_reads,
        s.payload_decodes,
        s.payload_decode.as_millis(),
        s.slot_tries,
        s.slot_rejects,
        s.overflow,
        s.carrier_bins,
        s.carrier_reads,
        s.carrier_reduced,
        s.carrier_lost,
        s.donors,
        s.banks,
        s.borrowed,
        s.skipped,
        s.no_fitting_slot,
        s.pool_full,
        s.static_left,
        s.loot_left,
        s.loot_donors,
        s.map_misfits,
        s.failures(Failure::AlignSize),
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
