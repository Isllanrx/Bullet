use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};
use tracing::{debug, info, warn};

use super::super::super::patch::SlotPatch;
use super::super::{original_times, restore_times};
use super::runs::{Piece, write_runs};
use crate::build::overlay_cache::compute_header_checksum;

pub(super) const INDEX_VERSION: u32 = 2;
pub(super) const SOURCES_DIR_NAME: &str = "_bullet_sources";
const INDEX_FILE: &str = "index.json";

static CLEAN: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

fn clean_copies() -> MutexGuard<'static, BTreeSet<PathBuf>> {
    CLEAN.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(super) fn note_clean(cached: &Path) {
    clean_copies().insert(cached.to_path_buf());
}

pub(super) fn forget_clean(cached: &Path) {
    clean_copies().remove(cached);
}

fn known_clean(cached: &Path) -> bool {
    clean_copies().contains(cached)
}

pub(super) fn is_link(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink())
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct PatchedRange {
    pub(super) offset: u64,
    pub(super) len: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct StagingRecord {
    pub(super) size: u64,
    pub(super) header_checksum: u64,
    #[serde(default)]
    pub(super) patched: Vec<PatchedRange>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub(super) struct StagingIndex {
    pub(super) version: u32,
    pub(super) entries: BTreeMap<String, StagingRecord>,
}

pub(super) fn volume_root(path: &Path) -> Option<PathBuf> {
    let mut components = path.components();
    let prefix = components.next()?;
    if !matches!(prefix, Component::Prefix(_)) {
        return None;
    }
    let root = components.next()?;
    if !matches!(root, Component::RootDir) {
        return None;
    }
    let mut out = PathBuf::new();
    out.push(prefix.as_os_str());
    out.push(root.as_os_str());
    Some(out)
}

#[must_use]
pub fn staging_root(game_dir: &Path) -> Option<PathBuf> {
    volume_root(game_dir).map(|root| root.join(SOURCES_DIR_NAME))
}

#[must_use]
pub fn is_bullet_prepared_folder(folder: &Path) -> bool {
    let index = folder.join(INDEX_FILE);
    folder.file_name().is_some_and(|n| n == SOURCES_DIR_NAME)
        && folder.symlink_metadata().is_ok_and(|meta| meta.is_dir())
        && index.symlink_metadata().is_ok_and(|meta| meta.is_file())
        && std::fs::read(index)
            .is_ok_and(|bytes| serde_json::from_slice::<StagingIndex>(&bytes).is_ok())
}

pub(super) fn rel_key(game_dir: &Path, wad: &Path) -> String {
    wad.strip_prefix(game_dir)
        .unwrap_or(wad)
        .to_string_lossy()
        .replace('\\', "/")
}

pub(super) fn source_path(root: &Path, key: &str) -> PathBuf {
    let mut path = root.to_path_buf();
    for part in key.split('/') {
        path.push(part);
    }
    path
}

pub(super) fn load_index(root: &Path) -> StagingIndex {
    let path = root.join(INDEX_FILE);
    let Ok(bytes) = std::fs::read(&path) else {
        return StagingIndex::default();
    };
    match serde_json::from_slice::<StagingIndex>(&bytes) {
        Ok(index) if index.version == INDEX_VERSION => index,
        Ok(_) => {
            info!(
                index = %path.display(),
                "The prepared file index was written by another version; it is rebuilt from scratch"
            );
            StagingIndex::default()
        }
        Err(e) => {
            warn!(index = %path.display(), error = %e, "The prepared file index is unreadable; it is rebuilt from scratch");
            StagingIndex::default()
        }
    }
}

pub(super) fn save_index(root: &Path, index: &StagingIndex, durable: bool) -> bool {
    let path = root.join(INDEX_FILE);
    let written = serde_json::to_vec_pretty(index)
        .map_err(|e| e.to_string())
        .and_then(|bytes| {
            bullet_platform::fs::atomic_write(&path, &bytes, durable).map_err(|e| e.to_string())
        });
    match written {
        Ok(()) => true,
        Err(error) => {
            warn!(index = %path.display(), error = %error, "The prepared file index was not written; the next match prepares the files again");
            false
        }
    }
}

pub(super) fn entry_matches(index: &StagingIndex, key: &str, full: &Path, cached: &Path) -> bool {
    let Some(record) = index.entries.get(key) else {
        return false;
    };
    if !record.patched.is_empty() && !known_clean(cached) {
        return false;
    }
    let Some((live_size, live_checksum)) = compute_header_checksum(full) else {
        return false;
    };
    if record.size != live_size || record.header_checksum != live_checksum {
        info!(
            wad = %full.display(),
            "The game file changed since it was prepared; it is prepared again before it is used"
        );
        return false;
    }
    std::fs::metadata(cached).is_ok_and(|metadata| metadata.len() == live_size)
}

fn repair_recorded(full: &Path, cached: &Path, ranges: &[PatchedRange]) -> bool {
    let Ok(mut source) = std::fs::File::open(full) else {
        return false;
    };
    let Ok(mut file) = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(cached)
    else {
        return false;
    };
    let stamp = original_times(&file);
    let pieces = ranges
        .iter()
        .map(|range| Piece {
            offset: range.offset,
            len: range.len,
            bytes: None,
            lead: &[],
            tail: &[],
        })
        .collect();
    if let Err(e) = write_runs(&mut source, &mut file, pieces) {
        warn!(
            copy = %cached.display(),
            error = %e,
            "The prepared file was not repaired from the game file; it is prepared again"
        );
        return false;
    }
    restore_times(&file, stamp, cached);
    true
}

fn flushed(cached: &Path) -> bool {
    std::fs::OpenOptions::new()
        .write(true)
        .open(cached)
        .and_then(|file| file.sync_data())
        .is_ok()
}

pub(super) fn repair_entry(
    root: &Path,
    index: &mut StagingIndex,
    key: &str,
    full: &Path,
    cached: &Path,
    settle: bool,
) -> bool {
    let Some(record) = index.entries.get(key) else {
        return false;
    };
    let clean = known_clean(cached);
    if record.patched.is_empty() || is_link(full) || (clean && !settle) {
        return false;
    }
    let ranges = record.patched.clone();
    let Some((live_size, live_checksum)) = compute_header_checksum(full) else {
        return false;
    };
    if record.size != live_size || record.header_checksum != live_checksum {
        return false;
    }
    if !std::fs::metadata(cached).is_ok_and(|m| m.len() == live_size) {
        return false;
    }
    if !clean && !repair_recorded(full, cached, &ranges) {
        return false;
    }
    note_clean(cached);
    debug!(
        copy = %cached.display(),
        ranges = ranges.len(),
        rewritten = !clean,
        settle,
        "The prepared file holds the game file's bytes again"
    );
    if settle && flushed(cached) {
        if let Some(record) = index.entries.get_mut(key) {
            record.patched.clear();
        }
        save_index(root, index, false);
    }
    !clean
}

pub(super) fn mark_patched(index: &mut StagingIndex, key: &str, slots: &[SlotPatch]) {
    let Some(record) = index.entries.get_mut(key) else {
        return;
    };
    for sp in slots {
        let Ok(len) = u64::try_from(sp.original.len()) else {
            continue;
        };
        let range = PatchedRange {
            offset: sp.data_offset,
            len,
        };
        if !record.patched.contains(&range) {
            record.patched.push(range);
        }
    }
}
