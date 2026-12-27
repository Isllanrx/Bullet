use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use tracing::{debug, info, warn};

use super::super::patch::{SlotPatch, WadAlignPatch};
use super::{original_times, resolve, restore_times, write_order};
use crate::error::InjectError;

mod copy;
mod index;
mod runs;

#[cfg(test)]
mod tests;

pub use copy::{
    learn_shared_sources, missing_space_mb, stage_missing, stage_paths, warm_shared_sources,
};
pub use index::{is_bullet_prepared_folder, staging_root};

use copy::stage_now;
use index::{
    entry_matches, forget_clean, load_index, mark_patched, note_clean, rel_key, repair_entry,
    save_index, source_path,
};
use runs::{Piece, write_runs};

static STAGING: Mutex<()> = Mutex::new(());

fn serial() -> MutexGuard<'static, ()> {
    STAGING.lock().unwrap_or_else(PoisonError::into_inner)
}

fn write_slots_to_source(
    cached: &Path,
    slots: &[SlotPatch],
    full: &Path,
) -> Result<usize, InjectError> {
    let io = InjectError::Io;
    let mut source = std::fs::File::open(full).map_err(io)?;
    let stamp = original_times(&source);
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(cached)
        .map_err(io)?;
    let pieces = slots
        .iter()
        .map(|sp| Piece {
            offset: sp.data_offset,
            len: u64::try_from(sp.chunk.len()).unwrap_or(u64::MAX),
            bytes: Some(sp.chunk.as_slice()),
            lead: sp.lead.as_slice(),
            tail: sp.tail.as_slice(),
        })
        .collect();
    let runs = write_runs(&mut source, &mut file, pieces).map_err(io)?;
    restore_times(&file, stamp, cached);
    Ok(runs.read)
}

fn clear_slots_in_source(cached: &Path, slots: &[SlotPatch]) -> bool {
    let Ok(mut file) = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(cached)
    else {
        return false;
    };
    let stamp = original_times(&file);
    for sp in slots.iter().rev() {
        if file.seek(SeekFrom::Start(sp.data_offset)).is_err()
            || file.write_all(&sp.original).is_err()
        {
            warn!(copy = %cached.display(), offset = sp.data_offset, "The prepared file was not cleaned; it is prepared again before the next match");
            return false;
        }
    }
    if file.flush().is_err() {
        return false;
    }
    restore_times(&file, stamp, cached);
    true
}

pub fn prepare_sources(
    game_dir: &Path,
    patch: &WadAlignPatch,
    stop: &dyn Fn() -> bool,
) -> Result<Vec<(PathBuf, PathBuf)>, InjectError> {
    match staging_root(game_dir) {
        Some(root) => prepare_under(&root, game_dir, patch, stop),
        None => Ok(Vec::new()),
    }
}

fn prepare_under(
    root: &Path,
    game_dir: &Path,
    patch: &WadAlignPatch,
    stop: &dyn Fn() -> bool,
) -> Result<Vec<(PathBuf, PathBuf)>, InjectError> {
    let started = Instant::now();
    let stopped = |copied: usize| {
        info!(
            copied,
            elapsed_ms = started.elapsed().as_millis(),
            "Preparing the game files stopped: the arm was abandoned or the game started; the copies made so far are kept"
        );
        Ok(Vec::new())
    };
    let _serial = serial();
    let wait_ms = started.elapsed().as_millis();
    let mut index = load_index(root);
    let mut planned: Vec<(String, PathBuf, PathBuf, &Vec<SlotPatch>)> = Vec::new();
    let mut repaired = 0usize;
    let mut copied = 0usize;
    for (wad, slots) in write_order(patch) {
        let full = resolve(game_dir, wad);
        let key = rel_key(game_dir, wad);
        let cached = source_path(root, &key);
        if repair_entry(root, &mut index, &key, &full, &cached, false) {
            repaired += 1;
        }
        if !entry_matches(&index, &key, &full, &cached) {
            if !stage_now(root, &mut index, &key, &full, &cached, stop) {
                if stop() {
                    return stopped(copied);
                }
                debug!(
                    wad = %full.display(),
                    "This game file is not prepared and is too large to prepare now"
                );
                return Ok(Vec::new());
            }
            copied += 1;
        }
        planned.push((key, full, cached, slots));
    }
    if stop() {
        return stopped(copied);
    }
    let check_ms = started.elapsed().as_millis();

    for (key, _, _, slots) in &planned {
        mark_patched(&mut index, key, slots);
    }
    if !save_index(root, &index, true) {
        return Ok(Vec::new());
    }
    let mut pairs: Vec<(PathBuf, PathBuf)> = Vec::with_capacity(planned.len());
    let mut game_reads = 0usize;
    for (_, full, cached, slots) in &planned {
        forget_clean(cached);
        match write_slots_to_source(cached, slots, full) {
            Ok(read) => game_reads += read,
            Err(e) => {
                for (_, _, done, undo) in planned.iter().take(pairs.len()) {
                    if clear_slots_in_source(done, undo) {
                        note_clean(done);
                    }
                }
                return Err(e);
            }
        }
        pairs.push((full.clone(), cached.clone()));
    }
    let slots: usize = planned.iter().map(|(_, _, _, slots)| slots.len()).sum();
    info!(
        wads = pairs.len(),
        slots,
        repaired,
        copied,
        game_reads,
        wait_ms,
        check_ms,
        total_ms = started.elapsed().as_millis(),
        root = %root.display(),
        "The prepared game files hold this match's patch"
    );
    Ok(pairs)
}

pub fn reset_sources(game_dir: &Path, patch: &WadAlignPatch) -> usize {
    let Some(root) = staging_root(game_dir) else {
        return 0;
    };
    let _serial = serial();
    let mut reverted = 0usize;
    for (wad, slots) in write_order(patch).into_iter().rev() {
        let key = rel_key(game_dir, wad);
        let cached = source_path(&root, &key);
        if cached.is_file() && clear_slots_in_source(&cached, slots) {
            note_clean(&cached);
            reverted += 1;
        }
    }
    debug!(
        wads = reverted,
        "Prepared game files are clean again and ready for the next match"
    );
    reverted
}
