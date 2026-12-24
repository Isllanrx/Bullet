use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use tracing::{info, warn};

use super::super::{file_times_for_copy, resolve, restore_times};
use super::index::{
    INDEX_VERSION, StagingIndex, StagingRecord, entry_matches, is_link, load_index, rel_key,
    repair_entry, save_index, source_path, staging_root,
};
use crate::build::overlay_cache::compute_header_checksum;

const COPY_BUFFER_BYTES: usize = 4 * 1024 * 1024;
const STAGE_FREE_MARGIN: u64 = if cfg!(test) {
    0
} else {
    5 * 1024 * 1024 * 1024
};
const ONE_FILE_FREE_MARGIN: u64 = if cfg!(test) { 0 } else { 1024 * 1024 * 1024 };
const MB: u64 = 1024 * 1024;

#[derive(Clone, Copy, Default)]
struct Shortage {
    wanted: u64,
    missing: u64,
}

impl Shortage {
    fn after(self, free: u64, wanted: u64) -> Self {
        let wanted = self.wanted.max(wanted);
        let missing = wanted.saturating_sub(free);
        Self {
            wanted: if missing > 0 { wanted } else { 0 },
            missing,
        }
    }
}

static SHORTAGE: Mutex<Shortage> = Mutex::new(Shortage {
    wanted: 0,
    missing: 0,
});

#[must_use]
pub fn missing_space_mb() -> Option<u64> {
    let shortage = *SHORTAGE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    (shortage.missing > 0).then(|| shortage.missing.div_ceil(MB))
}

pub(super) const STAGE_NOW_MAX: u64 = 512 * 1024 * 1024;

const SHARED_WADS: [&str; 7] = [
    "Global.wad.client",
    "UI.wad.client",
    "Bootstrap.windows.wad.client",
    "Map11.wad.client",
    "Map12.wad.client",
    "Map30.wad.client",
    "Map453.wad.client",
];

pub(super) fn copy_streaming(
    src: &Path,
    dst: &Path,
    stop: &dyn Fn() -> bool,
) -> std::io::Result<bool> {
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut reader = std::fs::File::open(src)?;
    let mut writer = std::fs::OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .open(dst)?;
    let mut buffer = vec![0u8; COPY_BUFFER_BYTES];
    loop {
        if stop() {
            return Ok(false);
        }
        let read = reader.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        writer.write_all(&buffer[..read])?;
    }
    writer.flush()?;
    restore_times(&writer, file_times_for_copy(&reader), dst);
    Ok(true)
}

pub(super) fn enough_free_space(root: &Path, needed: u64, margin: u64) -> bool {
    let wanted = needed.saturating_add(margin);
    let free = match bullet_platform::fs::get_disk_free_space(root) {
        Ok(free) => free,
        Err(e) => {
            warn!(root = %root.display(), error = %e, "Free space is unknown; the game files are not prepared");
            return false;
        }
    };
    let mut shortage = SHORTAGE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let before = *shortage;
    *shortage = before.after(free, wanted);
    if before.missing == 0 && shortage.missing > 0 {
        warn!(
            root = %root.display(),
            needed_mb = needed / MB,
            free_mb = free / MB,
            missing_mb = shortage.missing.div_ceil(MB),
            "Not enough free space to prepare the game files; skins that need them are refused until there is"
        );
    } else if before.missing > 0 && shortage.missing == 0 {
        info!(root = %root.display(), free_mb = free / MB, "There is room to prepare the game files again");
    }
    free >= wanted
}

pub(super) fn stage_one(
    index: &mut StagingIndex,
    key: &str,
    full: &Path,
    cached: &Path,
    stop: &dyn Fn() -> bool,
) -> bool {
    if is_link(full) {
        return false;
    }
    let Some((size, header_checksum)) = compute_header_checksum(full) else {
        return false;
    };
    match copy_streaming(full, cached, stop) {
        Ok(false) => {
            let _ = std::fs::remove_file(cached); // ignore-ok: a stopped copy leaves no partial file behind
            false
        }
        Ok(true) => {
            index.entries.insert(
                key.to_owned(),
                StagingRecord {
                    size,
                    header_checksum,
                    patched: Vec::new(),
                },
            );
            index.version = INDEX_VERSION;
            true
        }
        Err(e) => {
            warn!(wad = %full.display(), error = %e, "A game file was not prepared");
            let _ = std::fs::remove_file(cached); // ignore-ok: best-effort cleanup of a partial copy
            false
        }
    }
}

pub(super) fn stage_now(
    root: &Path,
    index: &mut StagingIndex,
    key: &str,
    full: &Path,
    cached: &Path,
    stop: &dyn Fn() -> bool,
) -> bool {
    let Ok(metadata) = std::fs::metadata(full) else {
        return false;
    };
    if metadata.len() > STAGE_NOW_MAX
        || !enough_free_space(root, metadata.len(), ONE_FILE_FREE_MARGIN)
    {
        return false;
    }
    let started = std::time::Instant::now();
    if !stage_one(index, key, full, cached, stop) || !save_index(root, index, false) {
        return false;
    }
    info!(
        wad = %full.display(),
        mb = metadata.len() / (1024 * 1024),
        elapsed_ms = started.elapsed().as_millis(),
        "This game file was prepared now"
    );
    entry_matches(index, key, full, cached)
}

fn is_current(index: &StagingIndex, key: &str, cached: &Path, size: u64, checksum: u64) -> bool {
    index
        .entries
        .get(key)
        .is_some_and(|record| record.size == size && record.header_checksum == checksum)
        && std::fs::metadata(cached).is_ok_and(|m| m.len() == size)
}

fn missing_bytes(game_dir: &Path, root: &Path, wads: &[PathBuf]) -> u64 {
    let index = load_index(root);
    let mut needed = 0u64;
    for wad in wads {
        let full = resolve(game_dir, wad);
        let key = rel_key(game_dir, wad);
        let cached = source_path(root, &key);
        if let Some((size, checksum)) = compute_header_checksum(&full)
            && !is_current(&index, &key, &cached, size, checksum)
        {
            needed += size;
        }
    }
    needed
}

#[derive(Default)]
pub(super) struct Staged {
    pub(super) copied: usize,
    pub(super) repaired: usize,
    bytes: u64,
}

pub(super) fn stage(
    game_dir: &Path,
    root: &Path,
    wads: &[PathBuf],
    settle: bool,
    stop: &dyn Fn() -> bool,
) -> Staged {
    let mut staged = Staged::default();
    let needed = missing_bytes(game_dir, root, wads);
    let margin = if settle {
        STAGE_FREE_MARGIN
    } else {
        ONE_FILE_FREE_MARGIN
    };
    let room = needed > 0
        && match std::fs::create_dir_all(root) {
            Ok(()) => enough_free_space(root, needed, margin),
            Err(e) => {
                warn!(root = %root.display(), error = %e, "The prepared file folder was not created");
                false
            }
        };
    for wad in wads {
        if stop() {
            break;
        }
        let full = resolve(game_dir, wad);
        let key = rel_key(game_dir, wad);
        let cached = source_path(root, &key);
        let _serial = super::serial();
        let mut index = load_index(root);
        let Some((size, checksum)) = compute_header_checksum(&full) else {
            continue;
        };
        if is_current(&index, &key, &cached, size, checksum) {
            if settle && repair_entry(root, &mut index, &key, &full, &cached, true) {
                staged.repaired += 1;
            }
            continue;
        }
        if room
            && stage_one(&mut index, &key, &full, &cached, stop)
            && save_index(root, &index, false)
        {
            staged.copied += 1;
            staged.bytes += size;
        }
    }
    staged
}

pub fn stage_paths(game_dir: &Path, wads: &[PathBuf]) -> usize {
    let Some(root) = staging_root(game_dir) else {
        return 0;
    };
    let started = std::time::Instant::now();
    let staged = stage(game_dir, &root, wads, true, &|| false);
    if staged.copied > 0 || staged.repaired > 0 {
        info!(
            wads = staged.copied,
            repaired = staged.repaired,
            mb = staged.bytes / (1024 * 1024),
            elapsed_ms = started.elapsed().as_millis(),
            root = %root.display(),
            "Game files prepared; matches use the prepared copies"
        );
    }
    staged.copied
}

pub fn stage_missing(game_dir: &Path, wads: &[PathBuf], stop: &dyn Fn() -> bool) -> usize {
    let Some(root) = staging_root(game_dir) else {
        return 0;
    };
    let started = std::time::Instant::now();
    let staged = stage(game_dir, &root, wads, false, stop);
    if staged.copied > 0 {
        info!(
            wads = staged.copied,
            of = wads.len(),
            mb = staged.bytes / (1024 * 1024),
            elapsed_ms = started.elapsed().as_millis(),
            "Game files were prepared ahead of the arm"
        );
    }
    staged.copied
}

fn already_staged(game_dir: &Path) -> Vec<PathBuf> {
    let Some(root) = staging_root(game_dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut stack = vec![root.clone()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => stack.push(path),
                Ok(kind) if kind.is_file() => {
                    let Ok(rel) = path.strip_prefix(&root) else {
                        continue;
                    };
                    let full = game_dir.join(rel);
                    if full.is_file() {
                        out.push(full);
                    }
                }
                _ => {}
            }
        }
    }
    out
}

fn shared_sources(game_dir: &Path) -> Vec<PathBuf> {
    let mut wads: Vec<PathBuf> = Vec::new();
    for name in SHARED_WADS {
        if let Some(found) = find_wad(game_dir, name) {
            wads.push(found);
        }
    }
    for wad in already_staged(game_dir) {
        if !wads.contains(&wad) {
            wads.push(wad);
        }
    }
    wads
}

pub fn warm_shared_sources(game_dir: &Path) -> usize {
    let wads = shared_sources(game_dir);
    if wads.is_empty() {
        return 0;
    }
    stage_paths(game_dir, &wads)
}

pub fn learn_shared_sources(game_dir: &Path) -> usize {
    crate::ltf::sources::learn(&shared_sources(game_dir))
}

fn find_wad(game_dir: &Path, name: &str) -> Option<PathBuf> {
    let mut stack = vec![game_dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => stack.push(path),
                Ok(kind) if kind.is_file() && entry.file_name().eq_ignore_ascii_case(name) => {
                    return Some(path);
                }
                _ => {}
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_small_file_that_fits_does_not_hide_that_the_shared_ones_do_not() {
        let shared = Shortage::default().after(3, 11);
        assert_eq!(shared.missing, 8);
        assert_eq!(shared.after(3, 2).missing, 8);
        assert_eq!(shared.after(6, 2).missing, 5);
        assert_eq!(shared.after(11, 2).missing, 0);
        assert_eq!(Shortage::default().after(3, 3).missing, 0);
    }
}
