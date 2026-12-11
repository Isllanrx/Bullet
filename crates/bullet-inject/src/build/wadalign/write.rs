use super::host_index::SKIPPABLE_TOTAL;
use super::patch::{SlotBackup, SlotPatch, TocEntry, WadAlignPatch};
use super::plan::Placement;
use crate::error::InjectError;
use bullet_wad::hash::content_checksum;
use bullet_wad::wad::{WAD_ENTRY_SIZE, WAD_HEADER_SIZE};
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use tracing::{debug, info, warn};

const SKIPPABLE_MAGIC: u32 = 0x184D_2A50;

fn patch_state_path() -> Option<PathBuf> {
    std::env::var("LOCALAPPDATA").ok().map(|d| {
        PathBuf::from(d)
            .join("Bullet")
            .join("state")
            .join("wadalign_active.json")
    })
}

fn write_patch_state(wad_paths: &[PathBuf]) {
    let Some(path) = patch_state_path() else {
        return;
    };
    let strings: Vec<_> = wad_paths
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    match serde_json::to_string(&strings) {
        Ok(json) => {
            let _ = std::fs::write(&path, json); // ignore-ok: state file is best-effort crash recovery
        }
        Err(e) => warn!(error = %e, "Could not serialize wadalign state"),
    }
}

fn clear_patch_state() {
    if let Some(path) = patch_state_path() {
        let _ = std::fs::remove_file(path); // ignore-ok: missing file is not an error on clean exit
    }
}

fn skippable_frame(original_toc: &[u8; 32]) -> [u8; 40] {
    let mut frame = [0u8; 40];
    frame[0..4].copy_from_slice(&SKIPPABLE_MAGIC.to_le_bytes());
    frame[4..8].copy_from_slice(&32u32.to_le_bytes());
    frame[8..40].copy_from_slice(original_toc);
    frame
}

fn new_toc_entry(
    mod_hash: u64,
    data_offset: u32,
    stored_len: u32,
    uncompressed_len: u32,
    checksum: u64,
) -> [u8; WAD_ENTRY_SIZE] {
    let mut entry = [0u8; WAD_ENTRY_SIZE];
    entry[0..8].copy_from_slice(&mod_hash.to_le_bytes());
    entry[8..12].copy_from_slice(&data_offset.to_le_bytes());
    entry[12..16].copy_from_slice(&stored_len.to_le_bytes());
    entry[16..20].copy_from_slice(&uncompressed_len.to_le_bytes());
    entry[20] = 1u8;
    entry[21..24].copy_from_slice(&[0u8; 3]);
    entry[24..32].copy_from_slice(&checksum.to_le_bytes());
    entry
}

fn read_slot_backup(
    file: &mut std::fs::File,
    toc_offset: u64,
    data_offset: u64,
    original_stored: usize,
) -> Result<SlotBackup, InjectError> {
    let io = |e: std::io::Error| InjectError::Io(e);
    file.seek(SeekFrom::Start(toc_offset)).map_err(io)?;
    let mut toc_bytes = [0u8; WAD_ENTRY_SIZE];
    file.read_exact(&mut toc_bytes).map_err(io)?;
    file.seek(SeekFrom::Start(data_offset)).map_err(io)?;
    let mut original_data = vec![0u8; original_stored];
    file.read_exact(&mut original_data).map_err(io)?;
    Ok(SlotBackup {
        data_offset,
        toc_offset,
        toc_entry: TocEntry { bytes: toc_bytes },
        original_data,
    })
}

pub fn build_wad_patches(
    placements: Vec<Placement>,
) -> Result<Vec<(PathBuf, Vec<SlotPatch>)>, InjectError> {
    let mut by_wad: HashMap<PathBuf, Vec<Placement>> = HashMap::new();
    for p in placements {
        by_wad.entry(p.slot.wad_path.clone()).or_default().push(p);
    }
    let mut result = Vec::new();
    for (wad_path, wad_placements) in by_wad {
        let io = |e: std::io::Error| InjectError::Io(e);
        let mut file = std::fs::OpenOptions::new()
            .read(true)
            .open(&wad_path)
            .map_err(io)?;
        let mut patches = Vec::with_capacity(wad_placements.len());
        for placement in &wad_placements {
            let slot = &placement.slot;
            let backup = read_slot_backup(
                &mut file,
                slot.toc_offset,
                slot.data_offset,
                slot.original_stored,
            )?;
            let frame = skippable_frame(&backup.toc_entry.bytes);
            let mut payload = Vec::with_capacity(SKIPPABLE_TOTAL + placement.compressed.len());
            payload.extend_from_slice(&frame);
            payload.extend_from_slice(&placement.compressed);
            let checksum = content_checksum(&payload);
            let stored_len = u32::try_from(payload.len()).map_err(|_| {
                InjectError::Overlay(format!(
                    "payload {} bytes exceeds u32 for {}",
                    payload.len(),
                    placement.entry.path
                ))
            })?;
            let uncompressed_len = u32::try_from(placement.entry.data.len()).map_err(|_| {
                InjectError::Overlay(format!(
                    "uncompressed size too large for {}",
                    placement.entry.path
                ))
            })?;
            patches.push(SlotPatch {
                mod_hash: placement.entry.hash,
                toc_offset: slot.toc_offset,
                data_offset: slot.data_offset,
                stored_len,
                uncompressed_len,
                checksum,
                payload,
                backup,
            });
        }
        result.push((wad_path, patches));
    }
    Ok(result)
}

pub fn apply(game_dir: &Path, patch: &WadAlignPatch) -> Result<usize, InjectError> {
    let mut written = 0usize;
    let io = |e: std::io::Error| InjectError::Io(e);
    let wad_paths: Vec<PathBuf> = patch
        .wads
        .keys()
        .map(|p| {
            if p.is_absolute() {
                p.clone()
            } else {
                game_dir.join(p)
            }
        })
        .collect();
    write_patch_state(&wad_paths);
    for (wad_path, patches) in &patch.wads {
        let full = if wad_path.is_absolute() {
            wad_path.clone()
        } else {
            game_dir.join(wad_path)
        };
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .open(&full)
            .map_err(io)?;
        for sp in patches {
            let data_offset_u32 = u32::try_from(sp.data_offset).map_err(|_| {
                InjectError::Overlay(format!(
                    "data offset {} out of range in {}",
                    sp.data_offset,
                    full.display()
                ))
            })?;
            let toc = new_toc_entry(
                sp.mod_hash,
                data_offset_u32,
                sp.stored_len,
                sp.uncompressed_len,
                sp.checksum,
            );
            file.seek(SeekFrom::Start(sp.data_offset)).map_err(io)?;
            file.write_all(&sp.payload).map_err(io)?;
            file.seek(SeekFrom::Start(sp.toc_offset)).map_err(io)?;
            file.write_all(&toc).map_err(io)?;
            written += 1;
            debug!(
                wad = %full.display(),
                mod_hash = format!("{:016x}", sp.mod_hash),
                stored = sp.stored_len,
                "Slot patched"
            );
        }
        file.flush().map_err(io)?;
    }
    Ok(written)
}

pub fn restore(game_dir: &Path, patch: &WadAlignPatch) -> Result<usize, InjectError> {
    let mut restored = 0usize;
    let io = |e: std::io::Error| InjectError::Io(e);
    for (wad_path, patches) in &patch.wads {
        let full = if wad_path.is_absolute() {
            wad_path.clone()
        } else {
            game_dir.join(wad_path)
        };
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .open(&full)
            .map_err(io)?;
        for sp in patches {
            file.seek(SeekFrom::Start(sp.backup.data_offset))
                .map_err(io)?;
            file.write_all(&sp.backup.original_data).map_err(io)?;
            file.seek(SeekFrom::Start(sp.backup.toc_offset))
                .map_err(io)?;
            file.write_all(&sp.backup.toc_entry.bytes).map_err(io)?;
            restored += 1;
            debug!(wad = %full.display(), "Slot restored");
        }
        file.flush().map_err(io)?;
    }
    clear_patch_state();
    Ok(restored)
}

pub fn scan_unrestored(_game_dir: &Path) -> Vec<PathBuf> {
    let Some(state_path) = patch_state_path() else {
        return Vec::new();
    };
    let json = match std::fs::read_to_string(&state_path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(e) => {
            warn!(error = %e, "Could not read wadalign state file");
            return Vec::new();
        }
    };
    let paths: Vec<String> = match serde_json::from_str(&json) {
        Ok(p) => p,
        Err(e) => {
            warn!(error = %e, "wadalign state file is corrupt; removing it");
            let _ = std::fs::remove_file(&state_path); // ignore-ok: corrupt state removed to avoid false positives
            return Vec::new();
        }
    };
    let dirty: Vec<PathBuf> = paths
        .into_iter()
        .map(PathBuf::from)
        .filter(|p| wad_has_skippable_entry(p))
        .collect();
    if !dirty.is_empty() {
        info!(
            files = dirty.len(),
            "on-disk WAD patches not restored from a previous session"
        );
    }
    dirty
}

fn wad_has_skippable_entry(wad_path: &Path) -> bool {
    let Ok(mut file) = std::fs::File::open(wad_path) else {
        return false;
    };
    let Ok(meta) = file.metadata() else {
        return false;
    };
    let file_len = meta.len() as usize;
    if file_len < WAD_HEADER_SIZE {
        return false;
    }
    let mut header = [0u8; WAD_HEADER_SIZE];
    if file.read_exact(&mut header).is_err() || &header[0..2] != b"RW" {
        return false;
    }
    let entry_count =
        u32::from_le_bytes([header[268], header[269], header[270], header[271]]) as usize;
    let toc_size = entry_count.saturating_mul(WAD_ENTRY_SIZE);
    if WAD_HEADER_SIZE.saturating_add(toc_size) > file_len {
        return false;
    }
    let mut toc = vec![0u8; toc_size];
    if file.read_exact(&mut toc).is_err() {
        return false;
    }
    for chunk in toc.chunks_exact(WAD_ENTRY_SIZE) {
        let data_offset = u32::from_le_bytes([chunk[8], chunk[9], chunk[10], chunk[11]]) as u64;
        let stored = u32::from_le_bytes([chunk[12], chunk[13], chunk[14], chunk[15]]) as usize;
        if stored < SKIPPABLE_TOTAL {
            continue;
        }
        if file.seek(SeekFrom::Start(data_offset)).is_err() {
            continue;
        }
        let mut prefix = [0u8; 4];
        if file.read_exact(&mut prefix).is_err() {
            continue;
        }
        let magic = u32::from_le_bytes(prefix);
        if (0x184D_2A50..=0x184D_2A5F).contains(&magic) {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patch_state_path_returns_some_on_windows() {
        let p = patch_state_path();
        assert!(p.is_some());
        let p = p.unwrap();
        assert!(p.to_string_lossy().ends_with("wadalign_active.json"));
    }

    #[test]
    fn scan_unrestored_no_state_file_returns_empty() {
        let result = scan_unrestored(std::path::Path::new("/nonexistent"));
        assert!(result.is_empty());
    }
}
