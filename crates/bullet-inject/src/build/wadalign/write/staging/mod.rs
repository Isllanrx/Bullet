use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use tracing::{debug, info, warn};

use super::super::patch::{SlotPatch, WadAlignPatch};
use super::{original_times, resolve, restore_times, write_order};
use crate::error::InjectError;

mod copy;
mod index;

#[cfg(test)]
mod tests;

pub use copy::{learn_shared_sources, stage_paths, warm_shared_sources};
pub use index::staging_root;

use copy::stage_now;
use index::{
    clear_patched, entry_matches, load_index, mark_patched, rel_key, repair_entry, source_path,
};

fn write_slots_to_source(
    cached: &Path,
    slots: &[SlotPatch],
    full: &Path,
) -> Result<(), InjectError> {
    let io = InjectError::Io;
    let stamp = std::fs::File::open(full)
        .ok()
        .and_then(|f| original_times(&f));
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(cached)
        .map_err(io)?;
    for sp in slots {
        file.seek(SeekFrom::Start(sp.data_offset)).map_err(io)?;
        file.write_all(&sp.chunk).map_err(io)?;
    }
    file.flush().map_err(io)?;
    restore_times(&file, stamp, cached);
    Ok(())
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
) -> Result<Vec<(PathBuf, PathBuf)>, InjectError> {
    let Some(root) = staging_root(game_dir) else {
        return Ok(Vec::new());
    };
    let mut index = load_index(&root);
    let mut planned: Vec<(String, PathBuf, PathBuf, &Vec<SlotPatch>)> = Vec::new();
    for (wad, slots) in write_order(patch) {
        let full = resolve(game_dir, wad);
        let key = rel_key(game_dir, wad);
        let cached = source_path(&root, &key);
        repair_entry(&root, &mut index, &key, &full, &cached);
        if !entry_matches(&index, &key, &full, &cached, slots)
            && !stage_now(&root, &mut index, &key, &full, &cached, slots)
        {
            debug!(
                wad = %full.display(),
                "This game file is not prepared and is too large to prepare now"
            );
            return Ok(Vec::new());
        }
        planned.push((key, full, cached, slots));
    }

    let mut pairs: Vec<(PathBuf, PathBuf)> = Vec::with_capacity(planned.len());
    for (key, full, cached, slots) in &planned {
        mark_patched(&root, &mut index, key, slots);
        if let Err(e) = write_slots_to_source(cached, slots, full) {
            for (done_key, _, done, undo) in planned.iter().take(pairs.len()) {
                if clear_slots_in_source(done, undo) {
                    clear_patched(&root, &mut index, done_key);
                }
            }
            return Err(e);
        }
        pairs.push((full.clone(), cached.clone()));
    }
    info!(
        wads = pairs.len(),
        root = %root.display(),
        "The prepared game files hold this match's patch"
    );
    Ok(pairs)
}

pub fn reset_sources(game_dir: &Path, patch: &WadAlignPatch) -> usize {
    let Some(root) = staging_root(game_dir) else {
        return 0;
    };
    let mut index = load_index(&root);
    let mut reverted = 0usize;
    for (wad, slots) in write_order(patch).into_iter().rev() {
        let key = rel_key(game_dir, wad);
        let cached = source_path(&root, &key);
        if cached.is_file() && clear_slots_in_source(&cached, slots) {
            clear_patched(&root, &mut index, &key);
            reverted += 1;
        }
    }
    debug!(
        wads = reverted,
        "Prepared game files are clean again and ready for the next match"
    );
    reverted
}
