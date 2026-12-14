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
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use tracing::{debug, error, info, warn};

pub struct WadAlignInput {
    pub path: String,
    pub data: Vec<u8>,
    pub path_hash: Option<u64>,
    pub wad_relpath: Option<std::path::PathBuf>,
    pub compression: bullet_wad::wad::CompressionType,
    pub uncompressed_size: usize,
    pub checksum: u64,
}

pub fn build_patch(
    game_dir: &Path,
    entries: &[WadAlignInput],
    cancel: &AtomicBool,
) -> Result<WadAlignPatch, InjectError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(InjectError::Cancelled);
    }
    let wanted: std::collections::HashSet<std::path::PathBuf> = entries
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
    let pass = borrow::run(&hosts, &mut mod_entries, first)?;
    if cancel.load(Ordering::Relaxed) {
        return Err(InjectError::Cancelled);
    }
    let own = pass.plan.placements.len();
    let borrowed = pass.borrowed.len();
    let mut placements = pass.plan.placements;
    placements.extend(pass.borrowed);
    let mut used: std::collections::HashSet<(std::path::PathBuf, u64)> = pass.plan.used;
    for placement in &placements {
        used.insert((placement.wad_path.clone(), placement.data_offset));
    }
    let skin0 = skin0::apply(&hosts, &mod_entries, &used)?;
    let skin0_slots = skin0.as_ref().map_or(0, |s| s.global_slots);
    if skin0.is_none()
        && borrowed > 0
        && mod_entries
            .iter()
            .any(|e| skin0::skin0_path_of(e).is_some())
    {
        error!(
            borrowed,
            "The skin0 stub found no host slot, so the borrowed assets would have nothing pointing at them; the patch is abandoned"
        );
        return Ok(WadAlignPatch::default());
    }
    if let Some(hosted) = skin0 {
        let own_skin0: std::collections::HashSet<(std::path::PathBuf, u64)> = hosted
            .placements
            .iter()
            .map(|p| (p.wad_path.clone(), p.data_offset))
            .collect();
        placements.retain(|p| !own_skin0.contains(&(p.wad_path.clone(), p.data_offset)));
        placements.extend(hosted.placements);
    }
    if placements.is_empty() {
        warn!(
            entries = entries.len(),
            satisfied = pass.plan.satisfied,
            "No mod entries placed in game WAD host slots"
        );
        return Ok(WadAlignPatch::default());
    }
    mirror_twins(&hosts, &mut placements);
    report_unplaced(&hosts, &mod_entries, &pass.plan.overflow, &placements);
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
        outcomes = ?entry_outcomes(&hosts, &mod_entries, &placements),
        "Mod entry outcomes: in = its bytes reached a slot, OUT = the game keeps its own asset"
    );
    let placed = placements.len();
    let key = patch_key(entries);
    let wad_patches = write::build_wad_patches(placements)?;
    let mut patch = WadAlignPatch {
        key,
        wads: std::collections::HashMap::new(),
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
    Ok(patch)
}

/// 同一路径在多个 WAD 里各有一份（Global 和 UI 都带部分 UX 资源、字体也在两处发货）。
/// 客户端读哪一份都可能，所以借到的槽必须把同一份字节写进它的 twins，
/// 否则会读到另一边没改过的原件（网格当字体解析，或皮肤找不到网格）。
fn mirror_twins(
    hosts: &host_index::HostIndex,
    placements: &mut Vec<plan::Placement>,
) {
    use std::collections::{HashMap, HashSet};
    let mut by_key: HashMap<(std::path::PathBuf, u64), u64> = HashMap::new();
    let mut by_hash: HashMap<u64, Vec<(std::path::PathBuf, u64, u64)>> = HashMap::new();
    for slots in hosts.values() {
        for slot in slots {
            if slot.shared {
                continue;
            }
            by_key.insert(
                (slot.wad_path.clone(), slot.data_offset),
                slot.path_hash,
            );
            by_hash.entry(slot.path_hash).or_default().push((
                slot.wad_path.clone(),
                slot.data_offset,
                slot.spec.checksum,
            ));
        }
    }
    let mut have: HashSet<(std::path::PathBuf, u64)> = placements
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
            // 只有槽规格完全一致（同一份 checksum）才镜像，尺寸不同写进去就是错的。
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

/// 哪些 mod 条目的字节真的落进了某个槽（自己的、借的、切片都算）。
/// 只按「是否在 placements 里」判定，不再拿借槽前的 overflow 列表当结论：
/// 那份列表里混着后来已经借到槽的条目，读日志会误以为它们没进游戏。
fn placed_hashes(
    hosts: &host_index::HostIndex,
    placements: &[plan::Placement],
) -> std::collections::HashSet<u64> {
    use std::collections::{HashMap, HashSet};
    let mut by_key: HashMap<(std::path::PathBuf, u64), u64> = HashMap::new();
    for slots in hosts.values() {
        for slot in slots {
            by_key.insert((slot.wad_path.clone(), slot.data_offset), slot.path_hash);
        }
    }
    placements
        .iter()
        .filter_map(|p| by_key.get(&(p.wad_path.clone(), p.data_offset)).copied())
        .collect::<HashSet<u64>>()
}

fn entry_outcomes(
    hosts: &host_index::HostIndex,
    entries: &[plan::ModEntry],
    placements: &[plan::Placement],
) -> Vec<String> {
    let in_game = placed_hashes(hosts, placements);
    entries
        .iter()
        .map(|e| {
            let name = if e.path.is_empty() {
                format!("{:016x}", e.hash)
            } else {
                e.path.clone()
            };
            let state = if in_game.contains(&e.hash) { "in" } else { "OUT" };
            format!("{state} {name} ({} B)", e.uncompressed_size)
        })
        .collect()
}

fn report_unplaced(
    hosts: &host_index::HostIndex,
    entries: &[plan::ModEntry],
    overflow: &[usize],
    placements: &[plan::Placement],
) {
    if overflow.is_empty() {
        return;
    }
    let in_game = placed_hashes(hosts, placements);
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
        return;
    }
    unplaced.sort_unstable_by_key(|(size, _)| std::cmp::Reverse(*size));
    let biggest: Vec<String> = unplaced
        .iter()
        .take(8)
        .map(|(size, name)| format!("{name} ({size} B)"))
        .collect();
    warn!(
        unplaced = unplaced.len(),
        biggest = ?biggest,
        "Mod entries found no host slot large enough; the game keeps its own asset for each of them"
    );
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
        let dir = std::path::Path::new("/nonexistent");
        let cancel = AtomicBool::new(true);
        let result = build_patch(dir, &[], &cancel);
        assert!(matches!(result, Err(crate::error::InjectError::Cancelled)));
    }

    #[test]
    fn build_patch_missing_dir_returns_empty_or_error() {
        let dir = std::path::Path::new("/nonexistent/game/that/does/not/exist");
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
