mod recovery;
pub mod staging;

pub use recovery::{recovery_record_pending, restore_from_disk, scan_unrestored};

use super::patch::{SlotPatch, WadAlignPatch};
use super::plan::Placement;
use crate::error::InjectError;
use bullet_wad::align::holds_patch;
use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use tracing::{error, info, trace, warn};
use xxhash_rust::xxh3::xxh3_64;

pub(in crate::build::wadalign) const PAGE_BYTES: u64 = 4096;

fn resolve(game_dir: &Path, wad_path: &Path) -> PathBuf {
    if wad_path.is_absolute() {
        wad_path.to_path_buf()
    } else {
        game_dir.join(wad_path)
    }
}

fn write_rank(wad: &Path) -> u8 {
    let name = wad
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if name.starts_with("global.") {
        0
    } else if wad
        .components()
        .any(|c| c.as_os_str().eq_ignore_ascii_case("Champions"))
    {
        2
    } else {
        1
    }
}

fn write_order(patch: &WadAlignPatch) -> Vec<(&PathBuf, &Vec<SlotPatch>)> {
    let mut wads: Vec<(&PathBuf, &Vec<SlotPatch>)> = patch.wads.iter().collect();
    wads.sort_by(|a, b| {
        write_rank(a.0)
            .cmp(&write_rank(b.0))
            .then_with(|| a.0.cmp(b.0))
    });
    wads
}

pub fn build_wad_patches(
    placements: Vec<Placement>,
    cancel: &AtomicBool,
) -> Result<Vec<(PathBuf, Vec<SlotPatch>)>, InjectError> {
    let mut by_wad: HashMap<PathBuf, Vec<Placement>> = HashMap::new();
    for p in placements {
        by_wad.entry(p.wad_path.clone()).or_default().push(p);
    }
    let io = |e: std::io::Error| InjectError::Io(e);
    let mut result = Vec::new();
    let mut occupied: Option<(PathBuf, u64)> = None;
    'wads: for (wad_path, mut wad_placements) in by_wad {
        if cancel.load(Ordering::Relaxed) {
            return Err(InjectError::Cancelled);
        }
        wad_placements.sort_by_key(|p| p.data_offset);
        let mut file = std::fs::File::open(&wad_path).map_err(io)?;
        let file_len = file.metadata().map_err(io)?.len();
        let mut patches = Vec::with_capacity(wad_placements.len());
        for placement in wad_placements {
            let (lead, original, tail) = read_framed(
                &mut file,
                file_len,
                placement.data_offset,
                placement.chunk.len(),
            )
            .map_err(io)?;
            if holds_patch(&original) {
                occupied = Some((wad_path.clone(), placement.data_offset));
                break 'wads;
            }
            patches.push(SlotPatch {
                data_offset: placement.data_offset,
                checksum: placement.checksum,
                chunk: placement.chunk,
                original,
                lead,
                tail,
            });
        }
        result.push((wad_path, patches));
    }
    if let Some((wad, offset)) = occupied {
        error!(wad = %wad.display(), offset, "Slot already holds a Bullet patch; its original bytes are gone from the file");
        return Err(InjectError::Overlay(format!(
            "{} already holds a Bullet patch at offset {offset}: a restore from a previous session is still pending, so the game's original bytes are not in the file and must not be overwritten. Restore the game files (Riot Client repair) before injecting again.",
            wad.display()
        )));
    }
    Ok(result)
}

type Framed = (Vec<u8>, Vec<u8>, Vec<u8>);

fn read_framed(
    file: &mut std::fs::File,
    file_len: u64,
    offset: u64,
    len: usize,
) -> std::io::Result<Framed> {
    let past_end = || {
        std::io::Error::new(
            std::io::ErrorKind::UnexpectedEof,
            format!("the slot at offset {offset} ends past the end of the game file"),
        )
    };
    let end = offset
        .checked_add(len as u64)
        .filter(|end| *end <= file_len)
        .ok_or_else(past_end)?;
    let start = offset - offset % PAGE_BYTES;
    let stop = end
        .div_ceil(PAGE_BYTES)
        .saturating_mul(PAGE_BYTES)
        .min(file_len);
    let head = usize::try_from(offset - start).map_err(|_| past_end())?;
    let mut lead = vec![0u8; usize::try_from(stop - start).map_err(|_| past_end())?];
    file.seek(SeekFrom::Start(start))?;
    file.read_exact(&mut lead)?;
    let tail = lead.split_off(head + len);
    let original = lead.split_off(head);
    lead.shrink_to_fit();
    Ok((lead, original, tail))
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

pub(in crate::build::wadalign) static HOLD_READ_WARNED: AtomicBool = AtomicBool::new(false);

pub(super) fn slot_holds_patch(file: &mut std::fs::File, offset: u64, len: usize) -> bool {
    let mut current = vec![0u8; len];
    let read = file
        .seek(SeekFrom::Start(offset))
        .and_then(|_| file.read_exact(&mut current));
    match read {
        Ok(()) => holds_patch(&current),
        Err(e) => {
            if !HOLD_READ_WARNED.swap(true, Ordering::Relaxed) {
                warn!(offset, len, error = %e, "Slot not readable while checking for a Bullet patch; it counts as unpatched, later failures in this plan are not logged");
            }
            false
        }
    }
}

pub(super) fn original_times(file: &std::fs::File) -> Option<std::fs::FileTimes> {
    let meta = file.metadata().ok()?;
    let times = std::fs::FileTimes::new()
        .set_modified(meta.modified().ok()?)
        .set_accessed(meta.accessed().ok()?);
    Some(times)
}

pub(super) fn file_times_for_copy(file: &std::fs::File) -> Option<std::fs::FileTimes> {
    let times = original_times(file)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileTimesExt;
        if let Ok(created) = file.metadata().and_then(|m| m.created()) {
            return Some(times.set_created(created));
        }
    }
    Some(times)
}

pub(super) fn restore_times(file: &std::fs::File, stamp: Option<std::fs::FileTimes>, wad: &Path) {
    let Some(times) = stamp else {
        warn!(wad = %wad.display(), "WAD timestamps could not be read, so the file keeps the time of this write");
        return;
    };
    if let Err(e) = file.set_times(times) {
        warn!(wad = %wad.display(), err = %e, "WAD timestamps not put back; the game launcher may see the file as modified");
    }
}

static PATCH_LOCK: Mutex<()> = Mutex::new(());

static LIVE_PATCH_KEY: AtomicU64 = AtomicU64::new(0);

pub(super) fn hold_patch_lock() -> std::sync::MutexGuard<'static, ()> {
    PATCH_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub fn apply(game_dir: &Path, patch: &WadAlignPatch) -> Result<usize, InjectError> {
    let _serialized = hold_patch_lock();
    LIVE_PATCH_KEY.store(patch.key, Ordering::SeqCst);
    recovery::write_recovery_state(game_dir, patch);
    let io = |e: std::io::Error| InjectError::Io(e);
    let mut written = 0usize;
    let mut bytes = 0u64;
    let mut touched: Vec<String> = Vec::with_capacity(patch.wads.len());
    for (wad, slots) in write_order(patch) {
        let full = resolve(game_dir, wad);
        let mut file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&full)
            .map_err(io)?;
        let stamp = original_times(&file);
        let mut wad_bytes = 0u64;
        for sp in slots {
            file.seek(SeekFrom::Start(sp.data_offset)).map_err(io)?;
            file.write_all(&sp.chunk).map_err(io)?;
            written += 1;
            wad_bytes += sp.chunk.len() as u64;
            trace!(wad = %full.display(), offset = sp.data_offset, len = sp.chunk.len(), "Slot bytes written in place");
        }
        file.flush().map_err(io)?;
        restore_times(&file, stamp, &full);
        bytes += wad_bytes;
        touched.push(format!("{}:{wad_bytes}", wad.display()));
    }
    info!(
        slots = written,
        wads = patch.wads.len(),
        bytes,
        touched = ?touched,
        "WadAlign patch applied in place"
    );
    Ok(written)
}

pub fn restore(game_dir: &Path, patch: &WadAlignPatch) -> Result<usize, InjectError> {
    restore_remaining(game_dir, patch, &HashSet::new())
}

pub fn restore_remaining(
    game_dir: &Path,
    patch: &WadAlignPatch,
    already_restored: &HashSet<PathBuf>,
) -> Result<usize, InjectError> {
    let _serialized = hold_patch_lock();
    if LIVE_PATCH_KEY.load(Ordering::SeqCst) != patch.key {
        info!(
            key = patch.key,
            "A newer patch replaced this one in the game's files; this one is not undone"
        );
        return Ok(0);
    }
    LIVE_PATCH_KEY.store(0, Ordering::SeqCst);
    let io = |e: std::io::Error| InjectError::Io(e);
    let mut restored = 0usize;
    let mut stopped: Option<(PathBuf, u64)> = None;
    'wads: for (wad, slots) in write_order(patch).into_iter().rev() {
        let full = resolve(game_dir, wad);
        if already_restored.contains(&full) {
            continue;
        }
        let mut file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&full)
            .map_err(io)?;
        let stamp = original_times(&file);
        for sp in slots.iter().rev() {
            if !slot_still_patched(&mut file, sp.data_offset, sp.original.len(), sp.checksum)? {
                stopped = Some((full.clone(), sp.data_offset));
                restore_times(&file, stamp, &full);
                break 'wads;
            }
            file.seek(SeekFrom::Start(sp.data_offset)).map_err(io)?;
            file.write_all(&sp.original).map_err(io)?;
            restored += 1;
        }
        file.flush().map_err(io)?;
        restore_times(&file, stamp, &full);
    }
    match stopped {
        Some((wad, offset)) => warn!(
            wad = %wad.display(),
            offset,
            restored,
            "Slot no longer holds Bullet bytes; restore stopped here and the recovery state is kept"
        ),
        None if restored > 0 || !already_restored.is_empty() => recovery::clear_recovery_state(),
        None => {}
    }
    Ok(restored)
}

#[cfg(test)]
static TEST_PATCH_SEQUENCE: Mutex<()> = Mutex::new(());

#[cfg(test)]
pub(super) fn one_patch_at_a_time() -> std::sync::MutexGuard<'static, ()> {
    TEST_PATCH_SEQUENCE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
mod frames_tests;
#[cfg(test)]
mod tests;
