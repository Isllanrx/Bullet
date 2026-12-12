pub mod borrow;
pub mod host_index;
pub mod patch;
pub mod plan;
pub mod write;

pub use patch::WadAlignPatch;
pub use write::{apply, restore, restore_from_disk, scan_unrestored};

use crate::error::InjectError;
use bullet_wad::hash::wad_path_hash;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use tracing::{info, warn};

pub struct WadAlignInput {
    pub path: String,
    pub data: Vec<u8>,
    pub path_hash: Option<u64>,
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
    let hosts = host_index::build(game_dir)?;
    if cancel.load(Ordering::Relaxed) {
        return Err(InjectError::Cancelled);
    }
    let mod_entries: Vec<plan::ModEntry> = entries
        .iter()
        .map(|e| plan::ModEntry {
            hash: e.path_hash.unwrap_or_else(|| wad_path_hash(&e.path)),
            path: e.path.clone(),
            data: e.data.clone(),
            compression: e.compression,
            uncompressed_size: e.uncompressed_size,
            checksum: e.checksum,
        })
        .collect();
    let placements = plan::compute(&hosts, mod_entries)?;
    if cancel.load(Ordering::Relaxed) {
        return Err(InjectError::Cancelled);
    }
    let placed = placements.len();
    if placements.is_empty() {
        warn!(
            entries = entries.len(),
            "No mod entries placed in game WAD host slots"
        );
        return Ok(WadAlignPatch::default());
    }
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
        slots = patch.slot_count(),
        wads = patch.wads.len(),
        "WadAlign patch computed"
    );
    Ok(patch)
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
