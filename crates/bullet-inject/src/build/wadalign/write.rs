use super::patch::{SlotPatch, WadAlignPatch};
use super::plan::Placement;
use crate::error::InjectError;
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use tracing::{debug, info, warn};
use xxhash_rust::xxh3::xxh3_64;

fn state_dir() -> Option<PathBuf> {
    std::env::var("LOCALAPPDATA")
        .ok()
        .map(|d| PathBuf::from(d).join("Bullet").join("state"))
}

fn applied_json_path() -> Option<PathBuf> {
    state_dir().map(|d| d.join("wadalign_applied.json"))
}

fn originals_pack_path() -> Option<PathBuf> {
    state_dir().map(|d| d.join("wadalign_originals.pack"))
}

#[derive(serde::Serialize, serde::Deserialize)]
struct AppliedSlot {
    offset: u64,
    len: u64,
    pack_at: u64,
    checksum: u64,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct AppliedWad {
    wad: String,
    slots: Vec<AppliedSlot>,
}

fn resolve(game_dir: &Path, wad_path: &Path) -> PathBuf {
    if wad_path.is_absolute() {
        wad_path.to_path_buf()
    } else {
        game_dir.join(wad_path)
    }
}

pub fn build_wad_patches(
    placements: Vec<Placement>,
) -> Result<Vec<(PathBuf, Vec<SlotPatch>)>, InjectError> {
    let mut by_wad: HashMap<PathBuf, Vec<Placement>> = HashMap::new();
    for p in placements {
        by_wad.entry(p.wad_path.clone()).or_default().push(p);
    }
    let io = |e: std::io::Error| InjectError::Io(e);
    let mut result = Vec::new();
    for (wad_path, mut wad_placements) in by_wad {
        wad_placements.sort_by_key(|p| p.data_offset);
        let mut file = std::fs::File::open(&wad_path).map_err(io)?;
        let mut patches = Vec::with_capacity(wad_placements.len());
        for placement in wad_placements {
            file.seek(SeekFrom::Start(placement.data_offset))
                .map_err(io)?;
            let mut original = vec![0u8; placement.chunk.len()];
            file.read_exact(&mut original).map_err(io)?;
            patches.push(SlotPatch {
                data_offset: placement.data_offset,
                checksum: placement.checksum,
                chunk: placement.chunk,
                original,
            });
        }
        result.push((wad_path, patches));
    }
    Ok(result)
}

fn slot_still_patched(
    file: &mut std::fs::File,
    offset: u64,
    len: usize,
    checksum: u64,
) -> Result<bool, InjectError> {
    let io = |e: std::io::Error| InjectError::Io(e);
    file.seek(SeekFrom::Start(offset)).map_err(io)?;
    let mut current = vec![0u8; len];
    if file.read_exact(&mut current).is_err() {
        return Ok(false);
    }
    Ok(xxh3_64(&current) == checksum)
}

fn write_recovery_state(game_dir: &Path, patch: &WadAlignPatch) {
    let (Some(json_p), Some(pack_p)) = (applied_json_path(), originals_pack_path()) else {
        return;
    };
    if let Some(dir) = json_p.parent() {
        let _ = std::fs::create_dir_all(dir); // ignore-ok: state dir is best-effort crash recovery
    }
    let mut pack = Vec::new();
    let mut manifest = Vec::new();
    for (wad, slots) in &patch.wads {
        let full = resolve(game_dir, wad);
        let mut aslots = Vec::with_capacity(slots.len());
        for sp in slots {
            let pack_at = pack.len() as u64;
            pack.extend_from_slice(&sp.original);
            aslots.push(AppliedSlot {
                offset: sp.data_offset,
                len: sp.original.len() as u64,
                pack_at,
                checksum: sp.checksum,
            });
        }
        manifest.push(AppliedWad {
            wad: full.to_string_lossy().into_owned(),
            slots: aslots,
        });
    }
    match serde_json::to_vec(&manifest) {
        Ok(json) => {
            let _ = std::fs::write(&pack_p, &pack); // ignore-ok: best-effort crash recovery pack
            let _ = std::fs::write(&json_p, json); // ignore-ok: best-effort crash recovery manifest
        }
        Err(e) => warn!(error = %e, "Could not serialize wadalign recovery manifest"),
    }
}

fn clear_recovery_state() {
    if let Some(p) = applied_json_path() {
        let _ = std::fs::remove_file(p); // ignore-ok: missing file is not an error on clean exit
    }
    if let Some(p) = originals_pack_path() {
        let _ = std::fs::remove_file(p); // ignore-ok: missing file is not an error on clean exit
    }
}

pub fn apply(game_dir: &Path, patch: &WadAlignPatch) -> Result<usize, InjectError> {
    write_recovery_state(game_dir, patch);
    let io = |e: std::io::Error| InjectError::Io(e);
    let mut written = 0usize;
    for (wad, slots) in &patch.wads {
        let full = resolve(game_dir, wad);
        let mut file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&full)
            .map_err(io)?;
        for sp in slots {
            file.seek(SeekFrom::Start(sp.data_offset)).map_err(io)?;
            file.write_all(&sp.chunk).map_err(io)?;
            written += 1;
            debug!(wad = %full.display(), offset = sp.data_offset, len = sp.chunk.len(), "Slot bytes written in place");
        }
        file.flush().map_err(io)?;
    }
    info!(
        slots = written,
        wads = patch.wads.len(),
        "WadAlign patch applied in place"
    );
    Ok(written)
}

pub fn restore(game_dir: &Path, patch: &WadAlignPatch) -> Result<usize, InjectError> {
    let io = |e: std::io::Error| InjectError::Io(e);
    let mut restored = 0usize;
    for (wad, slots) in &patch.wads {
        let full = resolve(game_dir, wad);
        let mut file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&full)
            .map_err(io)?;
        for sp in slots {
            if !slot_still_patched(&mut file, sp.data_offset, sp.original.len(), sp.checksum)? {
                warn!(wad = %full.display(), offset = sp.data_offset, "Slot no longer holds Bullet bytes; not restoring");
                continue;
            }
            file.seek(SeekFrom::Start(sp.data_offset)).map_err(io)?;
            file.write_all(&sp.original).map_err(io)?;
            restored += 1;
        }
        file.flush().map_err(io)?;
    }
    clear_recovery_state();
    Ok(restored)
}

fn read_manifest() -> Vec<AppliedWad> {
    let Some(json_p) = applied_json_path() else {
        return Vec::new();
    };
    let bytes = match std::fs::read(&json_p) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(e) => {
            warn!(error = %e, "Could not read wadalign recovery manifest");
            return Vec::new();
        }
    };
    match serde_json::from_slice(&bytes) {
        Ok(m) => m,
        Err(e) => {
            warn!(error = %e, "wadalign recovery manifest is corrupt; removing it");
            let _ = std::fs::remove_file(&json_p); // ignore-ok: corrupt manifest removed to avoid false positives
            Vec::new()
        }
    }
}

pub fn scan_unrestored(_game_dir: &Path) -> Vec<PathBuf> {
    let mut dirty = Vec::new();
    for wad in read_manifest() {
        let path = PathBuf::from(&wad.wad);
        let Ok(mut file) = std::fs::File::open(&path) else {
            continue;
        };
        let patched = wad.slots.iter().any(|s| {
            matches!(
                slot_still_patched(&mut file, s.offset, s.len as usize, s.checksum),
                Ok(true)
            )
        });
        if patched {
            dirty.push(path);
        }
    }
    if !dirty.is_empty() {
        info!(
            files = dirty.len(),
            "on-disk WAD patches not restored from a previous session"
        );
    }
    dirty
}

pub fn restore_from_disk(_game_dir: &Path) -> Result<usize, InjectError> {
    let manifest = read_manifest();
    if manifest.is_empty() {
        return Ok(0);
    }
    let io = |e: std::io::Error| InjectError::Io(e);
    let pack = match originals_pack_path().map(std::fs::read) {
        Some(Ok(p)) => p,
        _ => {
            warn!("wadalign recovery pack missing; cannot restore patched WADs from disk");
            return Ok(0);
        }
    };
    let mut restored = 0usize;
    for wad in &manifest {
        let path = PathBuf::from(&wad.wad);
        let mut file = match std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
        {
            Ok(f) => f,
            Err(e) => {
                warn!(wad = %path.display(), error = %e, "Cannot open patched WAD to restore");
                continue;
            }
        };
        for s in &wad.slots {
            let (start, end) = (s.pack_at as usize, (s.pack_at + s.len) as usize);
            let Some(original) = pack.get(start..end) else {
                warn!(wad = %path.display(), "recovery pack too short for slot; skipping");
                continue;
            };
            if !slot_still_patched(&mut file, s.offset, s.len as usize, s.checksum)? {
                continue;
            }
            file.seek(SeekFrom::Start(s.offset)).map_err(io)?;
            file.write_all(original).map_err(io)?;
            restored += 1;
        }
        file.flush().map_err(io)?;
    }
    clear_recovery_state();
    info!(
        slots = restored,
        "Patched WADs restored from on-disk recovery state"
    );
    Ok(restored)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bullet_wad::align::{align_zstd_chunk, slots_from_wad};
    use bullet_wad::writer::Payload;
    use bullet_wad::{WadFile, WadWriter, WriterEntry};
    use std::sync::Arc;

    fn temp_wad(bytes: &[u8]) -> PathBuf {
        let name = format!(
            "bullet-wadalign-{}-{}.wad.client",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let path = std::env::temp_dir().join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    fn one_zstd_wad(payload: &[u8]) -> (PathBuf, u64) {
        let frame = zstd::bulk::compress(payload, 3).unwrap();
        let hash = 0xA1B2_C3D4_E5F6_0789u64;
        let mut writer = WadWriter::default();
        writer.insert(
            hash,
            WriterEntry {
                kind: 3,
                subchunk_count: 0,
                first_subchunk: 0,
                uncompressed_size: payload.len() as u64,
                checksum: bullet_wad::hash::content_checksum(&frame),
                payload: Payload::Memory(Arc::from(frame)),
            },
        );
        let bytes = writer.to_bytes().unwrap();
        (temp_wad(&bytes), hash)
    }

    #[test]
    fn apply_then_restore_round_trips_a_slot_in_place() {
        let original_payload: Vec<u8> = (0..5000u32)
            .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
            .collect();
        let (wad_path, hash) = one_zstd_wad(&original_payload);

        let (data_offset, csz, usz, checksum) = {
            let wad = WadFile::open(&wad_path).unwrap();
            let slot = slots_from_wad(&wad)
                .into_iter()
                .find(|s| s.path_hash == hash)
                .unwrap();
            (
                slot.data_offset,
                slot.spec.csz,
                slot.spec.usz,
                slot.spec.checksum,
            )
        };

        let new_mod = vec![0x5Au8; 1000];
        let chunk = align_zstd_chunk(&new_mod, csz, usz, checksum).unwrap();
        let placement = Placement {
            wad_path: wad_path.clone(),
            data_offset,
            checksum,
            chunk,
        };
        let built = build_wad_patches(vec![placement]).unwrap();
        let mut patch = WadAlignPatch::default();
        for (p, slots) in built {
            patch.wads.insert(p, slots);
        }

        let game_dir = wad_path.parent().unwrap().to_path_buf();
        assert_eq!(apply(&game_dir, &patch).unwrap(), 1);

        {
            let wad = WadFile::open(&wad_path).unwrap();
            let entry = wad.entry(hash).unwrap();
            assert_eq!(entry.checksum, checksum, "TOC checksum must be unchanged");
            assert_eq!(entry.compressed_size, csz, "slot size must be unchanged");
            let raw = wad.read_raw(entry).unwrap();
            assert_eq!(
                zstd::decode_all(&raw[..]).unwrap(),
                new_mod,
                "game reads the mod"
            );
        }

        assert_eq!(restore(&game_dir, &patch).unwrap(), 1);
        {
            let wad = WadFile::open(&wad_path).unwrap();
            let entry = wad.entry(hash).unwrap();
            let raw = wad.read_raw(entry).unwrap();
            assert_eq!(
                zstd::decode_all(&raw[..]).unwrap(),
                original_payload,
                "original restored"
            );
        }
        let _ = std::fs::remove_file(&wad_path); // ignore-ok: test temp cleanup, failure is harmless
    }

    #[test]
    fn scan_unrestored_no_state_file_returns_empty() {
        if let Some(p) = applied_json_path() {
            let _ = std::fs::remove_file(p); // ignore-ok: test temp cleanup, failure is harmless
        }
        assert!(scan_unrestored(std::path::Path::new("/nonexistent")).is_empty());
    }
}
