pub mod borrow;
mod carriers;
pub mod content;
pub mod host_index;
pub mod kept;
pub mod patch;
pub mod plan;
mod skin0;
pub mod stats;
pub mod write;

pub use content::PatchStats;
pub use patch::{SlotKeys, WadAlignPatch};
pub use write::{
    apply, recovery_record_pending, restore, restore_from_disk, restore_remaining, scan_unrestored,
    staging,
};

use content::{entry_outcomes, report_unplaced};
use stats::entry_name;

use crate::error::InjectError;
use bullet_wad::hash::wad_path_hash;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use tracing::{debug, info, warn};

static ACTIVE_MAP_ID: AtomicU32 = AtomicU32::new(0);

pub fn set_active_map_id(map_id: Option<u32>) {
    ACTIVE_MAP_ID.store(map_id.unwrap_or(0), Ordering::Relaxed);
}

#[must_use]
pub fn active_map_id() -> Option<u32> {
    let raw = ACTIVE_MAP_ID.load(Ordering::Relaxed);
    (raw != 0).then_some(raw)
}

pub struct WadAlignInput {
    pub path: String,
    pub data: Vec<u8>,
    pub path_hash: Option<u64>,
    pub wad_relpath: Option<PathBuf>,
    pub compression: bullet_wad::wad::CompressionType,
    pub uncompressed_size: usize,
    pub checksum: u64,
}

pub fn prewarm_static_caches(game_dir: &Path) {
    let started = std::time::Instant::now();
    stats::begin();
    let hosts = match host_index::build_for(game_dir, &HashSet::new()) {
        Ok(hosts) => hosts,
        Err(e) => {
            warn!(
                game_dir = %game_dir.display(),
                elapsed_ms = started.elapsed().as_millis(),
                error = %e,
                "WadAlign static caches not prewarmed; the first match builds them while planning"
            );
            return;
        }
    };
    let donors = borrow::unloaded_donors_for(game_dir, &hosts);
    let loot = borrow::loot_donors(&hosts);
    let scan = stats::finish();
    info!(
        wads = hosts.len(),
        donors = donors.len(),
        loot_donors = loot.len(),
        wads_scanned = scan.wads_scanned,
        hits = scan.slot_mem_hits + scan.slot_disk_hits,
        disk_hits = scan.slot_disk_hits,
        misses = scan.toc_reads,
        elapsed_ms = started.elapsed().as_millis(),
        "WadAlign static caches prewarmed ahead of first match"
    );
}

pub fn build_patch(
    game_dir: &Path,
    entries: &[WadAlignInput],
    taken: &SlotKeys,
    cancel: &AtomicBool,
) -> Result<(WadAlignPatch, PatchStats), InjectError> {
    let started = std::time::Instant::now();
    let (hosts, mod_entries, pass) = plan_and_borrow(game_dir, entries, taken, cancel)?;
    let (mut patch, stats) = patch_of(&hosts, &mod_entries, pass, started, cancel)?;
    if !patch.is_empty() {
        patch.key = patch_key(entries);
    }
    Ok((patch, stats))
}

fn patch_of(
    hosts: &host_index::HostIndex,
    mod_entries: &[plan::ModEntry],
    pass: borrow::BorrowPass,
    started: std::time::Instant,
    cancel: &AtomicBool,
) -> Result<(WadAlignPatch, PatchStats), InjectError> {
    let own = pass.plan.placements.len();
    let borrowed = pass.borrowed.len();
    let skin0_slots = pass.skin0_slots;
    let placed_entries = pass.plan.placed_entries;
    let content = content::report(
        mod_entries,
        &placed_entries,
        &pass.plan.overflow,
        &pass.dropped,
        &pass.refused,
        &pass.unreferenced,
    );
    if content.kept_total > 0 {
        warn!(
            count = content.kept_total,
            bytes = content.kept_bytes,
            entries = ?content.kept,
            "Mod entries that reach no slot; the game keeps its own asset for each, so that texture, mesh or sound looks or sounds like the base game"
        );
    }
    let map_misfits = stats::map_misfits();
    if !map_misfits.is_empty() {
        warn!(
            count = map_misfits.len(),
            copies = ?content::capped(map_misfits, content::KEPT_CAP).0,
            "Mod BINs whose copy in a map archive does not fit; on that map the game may read its own version"
        );
    }
    let mut unreferenced: Vec<String> = mod_entries
        .iter()
        .filter(|e| pass.unreferenced.contains(&e.hash))
        .map(|e| format!("{} ({} B)", entry_name(e), e.uncompressed_size))
        .collect();
    unreferenced.sort_unstable();
    unreferenced.dedup();
    let unplaced = report_unplaced(mod_entries, &pass.plan.overflow, &placed_entries);
    let left_out = pass.refused.len() + pass.dropped.len() + unplaced.len();
    let mut stats = PatchStats {
        entries: mod_entries.len(),
        placed: own + borrowed,
        own,
        borrowed,
        redirects: pass.redirects.len(),
        skin0_slots,
        base_look: pass.base_look,
        rewritten: pass.rewritten,
        dropped: pass.dropped.len(),
        unplaced,
        short_of_donors: left_out + pass.lowered > 0,
        unreferenced,
        outcomes: entry_outcomes(mod_entries, &placed_entries),
        ..PatchStats::default()
    };
    let mut placements = pass.plan.placements;
    placements.extend(pass.borrowed);
    if placements.is_empty() {
        warn!(
            entries = mod_entries.len(),
            satisfied = pass.plan.satisfied,
            content = %content.summary,
            "No mod entries placed in game WAD host slots"
        );
        return Ok((WadAlignPatch::default(), stats));
    }
    let mut clock = stats::Clock::start();
    mirror_twins(hosts, &mut placements);
    stats.bank_risks = borrow::banks::audit::warn_risks(
        hosts,
        mod_entries,
        &placed_entries,
        &pass.redirects,
        &placements,
        active_map_id(),
    );
    debug!(
        slots = ?placements
            .iter()
            .map(|p| format!(
                "{}@{}:{}B",
                p.wad_path.file_name().and_then(|n| n.to_str()).unwrap_or("?"),
                p.data_offset,
                p.chunk.len()
            ))
            .collect::<Vec<_>>(),
        "Slots the patch actually writes"
    );
    debug!(
        outcomes = ?stats.outcomes,
        "Mod entry outcomes: in = its bytes reached a slot, OUT = the game keeps its own asset"
    );
    stats.placed = placements.len();
    let wad_patches = write::build_wad_patches(placements, cancel)?;
    clock.lap(stats::Step::WritePlan);
    let mut patch = WadAlignPatch::default();
    for (wad_path, patches) in wad_patches {
        patch.wads.insert(wad_path, patches);
    }
    info!(
        entries = mod_entries.len(),
        placed = stats.placed,
        own,
        borrowed,
        redirects = pass.redirects.len(),
        skin0_slots,
        rewritten = pass.rewritten,
        dropped = pass.dropped.len(),
        unreferenced = content.unreferenced,
        slots = patch.slot_count(),
        wads = patch.wads.len(),
        elapsed_ms = started.elapsed().as_millis(),
        content = %content.summary,
        vo_locale = %content.vo_locales,
        "WadAlign patch computed"
    );
    Ok((patch, stats))
}

pub fn plan_and_borrow(
    game_dir: &Path,
    entries: &[WadAlignInput],
    taken: &SlotKeys,
    cancel: &AtomicBool,
) -> Result<
    (
        host_index::HostIndex,
        Vec<plan::ModEntry>,
        borrow::BorrowPass,
    ),
    InjectError,
> {
    if cancel.load(Ordering::Relaxed) {
        return Err(InjectError::Cancelled);
    }
    let mut clock = stats::Clock::start();
    let wanted: HashSet<PathBuf> = entries
        .iter()
        .filter_map(|e| e.wad_relpath.as_ref())
        .map(|rel| game_dir.join(rel))
        .collect();
    let hosts = host_index::build_for(game_dir, &wanted)?;
    clock.lap(stats::Step::HostIndex);
    if cancel.load(Ordering::Relaxed) {
        return Err(InjectError::Cancelled);
    }
    let in_game = |e: &WadAlignInput| e.wad_relpath.as_ref().map(|rel| game_dir.join(rel));
    let as_mod_entry = |e: &WadAlignInput| plan::ModEntry {
        hash: e.path_hash.unwrap_or_else(|| wad_path_hash(&e.path)),
        path: e.path.clone(),
        game_wad: in_game(e),
        data: e.data.clone(),
        compression: e.compression,
        uncompressed_size: e.uncompressed_size,
        checksum: e.checksum,
    };
    let mut base_look: HashSet<PathBuf> = HashSet::new();
    loop {
        let (left_out, kept): (Vec<&WadAlignInput>, Vec<&WadAlignInput>) = entries
            .iter()
            .partition(|e| in_game(e).is_some_and(|wad| base_look.contains(&wad)));
        let mut mod_entries: Vec<plan::ModEntry> = kept.into_iter().map(as_mod_entry).collect();
        let mut first = plan::compute(&hosts, &mod_entries, cancel)?;
        first.used.extend(taken.iter().cloned());
        clock.lap(stats::Step::Own);
        stats::record(|s| {
            s.satisfied = first.satisfied as u64;
            s.own = first.placements.len() as u64;
            s.overflow = first.overflow.len() as u64;
        });
        if cancel.load(Ordering::Relaxed) {
            return Err(InjectError::Cancelled);
        }
        let mut pass = carriers::run(game_dir, &hosts, &mut mod_entries, first, cancel)?;
        if cancel.load(Ordering::Relaxed) {
            return Err(InjectError::Cancelled);
        }
        let lost = skin0::left_unplaced(&mod_entries, &pass);
        if lost.is_empty() {
            for entry in left_out {
                pass.plan.overflow.push(mod_entries.len());
                mod_entries.push(as_mod_entry(entry));
            }
            pass.base_look = !base_look.is_empty();
            return Ok((hosts, mod_entries, pass));
        }
        for wad in &lost {
            warn!(
                wad = %wad.display(),
                "The main skin BIN fits nowhere; this champion's files are left out and the game's own look is shown"
            );
        }
        base_look.extend(lost);
    }
}

fn mirror_twins(hosts: &host_index::HostIndex, placements: &mut Vec<plan::Placement>) {
    let mut by_key: HashMap<(PathBuf, u64), u64> = HashMap::new();
    let mut by_hash: HashMap<u64, Vec<(PathBuf, u64, u64)>> = HashMap::new();
    for slots in hosts.values() {
        for slot in slots {
            if slot.shared {
                continue;
            }
            by_key.insert((slot.wad_path.clone(), slot.data_offset), slot.path_hash);
            by_hash.entry(slot.path_hash).or_default().push((
                slot.wad_path.clone(),
                slot.data_offset,
                slot.spec.checksum,
            ));
        }
    }
    let mut have: HashSet<(PathBuf, u64)> = placements
        .iter()
        .map(|p| (p.wad_path.clone(), p.data_offset))
        .collect();
    let mut extra = Vec::new();
    for p in placements.iter() {
        let Some(hash) = by_key.get(&(p.wad_path.clone(), p.data_offset)).copied() else {
            continue;
        };
        let Some(twins) = by_hash.get(&hash) else {
            continue;
        };
        for (wad, offset, checksum) in twins {
            if *wad == p.wad_path && *offset == p.data_offset {
                continue;
            }
            if *checksum != p.checksum || have.contains(&(wad.clone(), *offset)) {
                continue;
            }
            extra.push(plan::Placement {
                wad_path: wad.clone(),
                data_offset: *offset,
                checksum: *checksum,
                chunk: p.chunk.clone(),
            });
            have.insert((wad.clone(), *offset));
        }
    }
    placements.extend(extra);
}

fn patch_key(entries: &[WadAlignInput]) -> u64 {
    let mut h = xxhash_rust::xxh3::Xxh3::new();
    for e in entries {
        let hash = e.path_hash.unwrap_or_else(|| wad_path_hash(&e.path));
        h.update(&hash.to_le_bytes());
        h.update(&(e.data.len() as u64).to_le_bytes());
    }
    h.digest()
}

#[cfg(test)]
#[path = "plan_tests/build.rs"]
mod tests;
