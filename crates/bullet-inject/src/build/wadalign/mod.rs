pub mod borrow;
pub mod host_index;
pub mod patch;
pub mod plan;
mod skin0;
pub mod write;

pub use patch::WadAlignPatch;
pub use write::{apply, restore, restore_from_disk, scan_unrestored};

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

#[derive(Debug, Default, Clone)]
pub struct PatchStats {
    pub entries: usize,
    pub placed: usize,
    pub own: usize,
    pub borrowed: usize,
    pub redirects: usize,
    pub skin0_slots: usize,
    pub rewritten: usize,
    pub dropped: usize,
    pub unplaced: Vec<String>,
    pub outcomes: Vec<String>,
}

pub fn prewarm_static_caches(game_dir: &Path) {
    let started = std::time::Instant::now();
    let Ok(hosts) = host_index::build_for(game_dir, &HashSet::new()) else {
        return;
    };
    let donors = borrow::unloaded_donors_for(game_dir, &hosts);
    info!(
        wads = hosts.len(),
        donors = donors.len(),
        elapsed_ms = started.elapsed().as_millis(),
        "WadAlign static caches prewarmed ahead of first match"
    );
}

pub fn build_patch(
    game_dir: &Path,
    entries: &[WadAlignInput],
    cancel: &AtomicBool,
) -> Result<WadAlignPatch, InjectError> {
    build_patch_with_stats(game_dir, entries, cancel).map(|(patch, _)| patch)
}

pub fn build_patch_with_stats(
    game_dir: &Path,
    entries: &[WadAlignInput],
    cancel: &AtomicBool,
) -> Result<(WadAlignPatch, PatchStats), InjectError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(InjectError::Cancelled);
    }
    let wanted: HashSet<PathBuf> = entries
        .iter()
        .filter_map(|e| e.wad_relpath.as_ref())
        .map(|rel| game_dir.join(rel))
        .collect();
    let hosts = host_index::build_for(game_dir, &wanted)?;
    if cancel.load(Ordering::Relaxed) {
        return Err(InjectError::Cancelled);
    }
    let mut mod_entries: Vec<plan::ModEntry> = entries
        .iter()
        .map(|e| plan::ModEntry {
            hash: e.path_hash.unwrap_or_else(|| wad_path_hash(&e.path)),
            path: e.path.clone(),
            game_wad: e.wad_relpath.as_ref().map(|rel| game_dir.join(rel)),
            data: e.data.clone(),
            compression: e.compression,
            uncompressed_size: e.uncompressed_size,
            checksum: e.checksum,
        })
        .collect();
    let first = plan::compute(&hosts, &mod_entries)?;
    if cancel.load(Ordering::Relaxed) {
        return Err(InjectError::Cancelled);
    }
    let pass = borrow::run_in(Some(game_dir), &hosts, &mut mod_entries, first)?;
    if cancel.load(Ordering::Relaxed) {
        return Err(InjectError::Cancelled);
    }
    if pass.abandoned {
        return Ok((WadAlignPatch::default(), PatchStats::default()));
    }
    let own = pass.plan.placements.len();
    let borrowed = pass.borrowed.len();
    let skin0_slots = pass.skin0_slots;
    let placed_entries = pass.plan.placed_entries;
    let mut placements = pass.plan.placements;
    placements.extend(pass.borrowed);
    if placements.is_empty() {
        warn!(
            entries = entries.len(),
            satisfied = pass.plan.satisfied,
            "No mod entries placed in game WAD host slots"
        );
        return Ok((WadAlignPatch::default(), PatchStats::default()));
    }
    mirror_twins(&hosts, &mut placements);
    let unplaced = report_unplaced(&mod_entries, &pass.plan.overflow, &placed_entries);
    let outcomes = entry_outcomes(&mod_entries, &placed_entries);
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
        outcomes = ?outcomes,
        "Mod entry outcomes: in = its bytes reached a slot, OUT = the game keeps its own asset"
    );
    let placed = placements.len();
    let key = patch_key(entries);
    let wad_patches = write::build_wad_patches(placements)?;
    let mut patch = WadAlignPatch {
        key,
        wads: HashMap::new(),
    };
    for (wad_path, patches) in wad_patches {
        patch.wads.insert(wad_path, patches);
    }
    info!(
        entries = entries.len(),
        placed,
        own,
        borrowed,
        redirects = pass.redirects.len(),
        skin0_slots,
        rewritten = pass.rewritten,
        dropped = pass.dropped,
        slots = patch.slot_count(),
        wads = patch.wads.len(),
        "WadAlign patch computed"
    );
    let stats = PatchStats {
        entries: entries.len(),
        placed,
        own,
        borrowed,
        redirects: pass.redirects.len(),
        skin0_slots,
        rewritten: pass.rewritten,
        dropped: pass.dropped,
        unplaced,
        outcomes,
    };
    Ok((patch, stats))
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

fn entry_outcomes(entries: &[plan::ModEntry], in_game: &HashSet<u64>) -> Vec<String> {
    entries
        .iter()
        .map(|e| {
            let name = if e.path.is_empty() {
                format!("{:016x}", e.hash)
            } else {
                e.path.clone()
            };
            let state = if in_game.contains(&e.hash) {
                "in"
            } else {
                "OUT"
            };
            format!("{state} {name} ({} B)", e.uncompressed_size)
        })
        .collect()
}

fn report_unplaced(
    entries: &[plan::ModEntry],
    overflow: &[usize],
    in_game: &HashSet<u64>,
) -> Vec<String> {
    if overflow.is_empty() {
        return Vec::new();
    }
    let mut unplaced: Vec<(usize, String)> = overflow
        .iter()
        .filter_map(|i| entries.get(*i))
        .filter(|e| !in_game.contains(&e.hash))
        .map(|e| {
            let name = if e.path.is_empty() {
                format!("{:016x}", e.hash)
            } else {
                e.path.clone()
            };
            (e.uncompressed_size, name)
        })
        .collect();
    if unplaced.is_empty() {
        return Vec::new();
    }
    unplaced.sort_unstable_by_key(|(size, _)| std::cmp::Reverse(*size));
    let all: Vec<String> = unplaced
        .iter()
        .map(|(size, name)| format!("{name} ({size} B)"))
        .collect();
    let biggest: Vec<String> = all.iter().take(8).cloned().collect();
    warn!(
        unplaced = unplaced.len(),
        biggest = ?biggest,
        "Mod entries found no host slot large enough; the game keeps its own asset for each of them"
    );
    all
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
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    fn inp(path: &str, data: &[u8]) -> WadAlignInput {
        WadAlignInput {
            path: path.into(),
            data: data.to_vec(),
            path_hash: None,
            wad_relpath: None,
            compression: bullet_wad::wad::CompressionType::Zstd,
            uncompressed_size: data.len(),
            checksum: 0,
        }
    }

    fn inp_hash(hash: u64, data: &[u8]) -> WadAlignInput {
        WadAlignInput {
            path: String::new(),
            data: data.to_vec(),
            path_hash: Some(hash),
            wad_relpath: None,
            compression: bullet_wad::wad::CompressionType::Zstd,
            uncompressed_size: data.len(),
            checksum: 0,
        }
    }

    #[test]
    fn wad_align_input_path_field() {
        let e = inp("Champions/Aatrox.wad.client", &[1, 2, 3]);
        assert_eq!(e.path, "Champions/Aatrox.wad.client");
        assert_eq!(e.data.len(), 3);
        assert!(e.path_hash.is_none());
    }

    #[test]
    fn wad_align_input_hash_override() {
        let e = inp_hash(0xdeadbeef_cafebabe, &[7, 8]);
        assert_eq!(e.path_hash, Some(0xdeadbeef_cafebabe));
        assert!(e.path.is_empty());
    }

    #[test]
    fn patch_key_deterministic() {
        let entries = vec![inp("a.wad", &[1]), inp("b.wad", &[2, 3])];
        assert_eq!(patch_key(&entries), patch_key(&entries));
    }

    #[test]
    fn patch_key_differs_on_different_path() {
        assert_ne!(
            patch_key(&[inp("x.wad", &[1])]),
            patch_key(&[inp("y.wad", &[1])])
        );
    }

    #[test]
    fn patch_key_hash_override_differs_from_path() {
        let with_hash = vec![inp_hash(0xdeadbeef_cafebabe, &[1])];
        let with_path = vec![inp("some/path.bin", &[1])];
        assert_ne!(patch_key(&with_hash), patch_key(&with_path));
    }

    #[test]
    fn patch_key_same_hash_override_same_key() {
        let a = vec![inp_hash(42, &[1])];
        let b = vec![inp_hash(42, &[1])];
        assert_eq!(patch_key(&a), patch_key(&b));
    }

    #[test]
    fn build_patch_cancel_returns_cancelled() {
        let dir = Path::new("/nonexistent");
        let cancel = AtomicBool::new(true);
        let result = build_patch(dir, &[], &cancel);
        assert!(matches!(result, Err(InjectError::Cancelled)));
    }

    #[test]
    fn build_patch_missing_dir_returns_empty_or_error() {
        let dir = Path::new("/nonexistent/game/that/does/not/exist");
        let cancel = AtomicBool::new(false);
        let result = build_patch(dir, &[inp("a.wad", &[42])], &cancel);
        if let Ok(p) = result {
            assert!(p.is_empty());
        }
    }

    #[test]
    fn wad_align_patch_default_is_empty() {
        let p = WadAlignPatch::default();
        assert!(p.is_empty());
        assert_eq!(p.slot_count(), 0);
    }
}
