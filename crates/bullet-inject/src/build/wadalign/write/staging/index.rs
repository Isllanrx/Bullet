use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use tracing::{info, warn};

use super::super::super::patch::SlotPatch;
use super::super::{original_times, restore_times};
use crate::build::overlay_cache::compute_header_checksum;

pub(super) const INDEX_VERSION: u32 = 2;
pub(super) const SOURCES_DIR_NAME: &str = "_bullet_sources";
const INDEX_FILE: &str = "index.json";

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

pub(super) fn save_index(root: &Path, index: &StagingIndex) {
    let path = root.join(INDEX_FILE);
    let Ok(bytes) = serde_json::to_vec_pretty(index) else {
        return;
    };
    if let Err(e) = std::fs::write(&path, &bytes) {
        warn!(index = %path.display(), error = %e, "The prepared file index was not written; the next match prepares the files again");
    }
}

pub(super) fn entry_matches(
    index: &StagingIndex,
    key: &str,
    full: &Path,
    cached: &Path,
    slots: &[SlotPatch],
) -> bool {
    let Some(record) = index.entries.get(key) else {
        return false;
    };
    if !record.patched.is_empty() {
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
    let Ok(metadata) = std::fs::metadata(cached) else {
        return false;
    };
    if metadata.len() != live_size {
        return false;
    }
    let Ok(mut file) = std::fs::File::open(cached) else {
        return false;
    };
    for sp in slots {
        if super::super::slot_holds_patch(&mut file, sp.data_offset, sp.original.len()) {
            warn!(
                copy = %cached.display(),
                offset = sp.data_offset,
                "The prepared file still holds a Bullet patch; it is prepared again instead of reused"
            );
            return false;
        }
    }
    true
}

fn copy_range(source: &mut std::fs::File, target: &mut std::fs::File, range: PatchedRange) -> bool {
    let Ok(len) = usize::try_from(range.len) else {
        return false;
    };
    let mut buffer = vec![0u8; len];
    source.seek(SeekFrom::Start(range.offset)).is_ok()
        && source.read_exact(&mut buffer).is_ok()
        && target.seek(SeekFrom::Start(range.offset)).is_ok()
        && target.write_all(&buffer).is_ok()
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
    for range in ranges {
        if !copy_range(&mut source, &mut file, *range) {
            warn!(
                copy = %cached.display(),
                offset = range.offset,
                "The prepared file was not repaired from the game file; it is prepared again"
            );
            return false;
        }
    }
    if file.flush().is_err() {
        return false;
    }
    restore_times(&file, stamp, cached);
    true
}

pub(super) fn repair_entry(
    root: &Path,
    index: &mut StagingIndex,
    key: &str,
    full: &Path,
    cached: &Path,
) {
    let Some(record) = index.entries.get(key) else {
        return;
    };
    if record.patched.is_empty() {
        return;
    }
    let ranges = record.patched.clone();
    let Some((live_size, live_checksum)) = compute_header_checksum(full) else {
        return;
    };
    if record.size != live_size || record.header_checksum != live_checksum {
        return;
    }
    if !std::fs::metadata(cached).is_ok_and(|m| m.len() == live_size) {
        return;
    }
    if !repair_recorded(full, cached, &ranges) {
        return;
    }
    if let Some(record) = index.entries.get_mut(key) {
        record.patched.clear();
    }
    save_index(root, index);
    info!(
        copy = %cached.display(),
        ranges = ranges.len(),
        "The prepared file was repaired from the game file instead of copied again"
    );
}

pub(super) fn mark_patched(root: &Path, index: &mut StagingIndex, key: &str, slots: &[SlotPatch]) {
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
    save_index(root, index);
}

pub(super) fn clear_patched(root: &Path, index: &mut StagingIndex, key: &str) {
    let Some(record) = index.entries.get_mut(key) else {
        return;
    };
    if record.patched.is_empty() {
        return;
    }
    record.patched.clear();
    save_index(root, index);
}
