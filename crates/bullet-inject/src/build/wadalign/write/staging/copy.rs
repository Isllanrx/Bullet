use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use tracing::{info, warn};

use super::super::super::patch::SlotPatch;
use super::super::{file_times_for_copy, resolve, restore_times};
use super::index::{
    INDEX_VERSION, StagingIndex, StagingRecord, entry_matches, load_index, rel_key, repair_entry,
    save_index, source_path, staging_root,
};
use crate::build::overlay_cache::compute_header_checksum;

const COPY_BUFFER_BYTES: usize = 4 * 1024 * 1024;
const STAGE_FREE_MARGIN: u64 = 5 * 1024 * 1024 * 1024;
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

pub(super) fn copy_streaming(src: &Path, dst: &Path) -> std::io::Result<()> {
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
        let read = reader.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        writer.write_all(&buffer[..read])?;
    }
    writer.flush()?;
    restore_times(&writer, file_times_for_copy(&reader), dst);
    Ok(())
}

pub(super) fn enough_free_space(root: &Path, needed: u64) -> bool {
    match bullet_platform::fs::get_disk_free_space(root) {
        Ok(free) if free < needed.saturating_add(STAGE_FREE_MARGIN) => {
            warn!(
                root = %root.display(),
                needed_mb = needed / (1024 * 1024),
                free_mb = free / (1024 * 1024),
                "Not enough free space to prepare the game files"
            );
            false
        }
        Ok(_) => true,
        Err(e) => {
            warn!(root = %root.display(), error = %e, "Free space is unknown; the game files are not prepared");
            false
        }
    }
}

pub(super) fn stage_one(index: &mut StagingIndex, key: &str, full: &Path, cached: &Path) -> bool {
    let Some((size, header_checksum)) = compute_header_checksum(full) else {
        return false;
    };
    match copy_streaming(full, cached) {
        Ok(()) => {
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
    slots: &[SlotPatch],
) -> bool {
    let Ok(metadata) = std::fs::metadata(full) else {
        return false;
    };
    if metadata.len() > STAGE_NOW_MAX || !enough_free_space(root, metadata.len()) {
        return false;
    }
    let started = std::time::Instant::now();
    if !stage_one(index, key, full, cached) {
        return false;
    }
    save_index(root, index);
    info!(
        wad = %full.display(),
        mb = metadata.len() / (1024 * 1024),
        elapsed_ms = started.elapsed().as_millis(),
        "This game file was prepared now"
    );
    entry_matches(index, key, full, cached, slots)
}

pub fn stage_paths(game_dir: &Path, wads: &[PathBuf]) -> usize {
    let Some(root) = staging_root(game_dir) else {
        return 0;
    };
    let mut index = load_index(&root);
    let mut missing: Vec<(String, PathBuf, PathBuf)> = Vec::new();
    let mut needed = 0u64;
    for wad in wads {
        let full = resolve(game_dir, wad);
        let key = rel_key(game_dir, wad);
        let cached = source_path(&root, &key);
        let Some((size, header_checksum)) = compute_header_checksum(&full) else {
            continue;
        };
        let current =
            index.entries.get(&key).is_some_and(|record| {
                record.size == size && record.header_checksum == header_checksum
            }) && std::fs::metadata(&cached).is_ok_and(|m| m.len() == size);
        if current {
            repair_entry(&root, &mut index, &key, &full, &cached);
            continue;
        }
        needed += size;
        missing.push((key, full, cached));
    }
    if missing.is_empty() {
        return 0;
    }
    if let Err(e) = std::fs::create_dir_all(&root) {
        warn!(root = %root.display(), error = %e, "The prepared file folder was not created");
        return 0;
    }
    if !enough_free_space(&root, needed) {
        return 0;
    }

    let started = std::time::Instant::now();
    let mut seeded = 0usize;
    for (key, full, cached) in missing {
        if stage_one(&mut index, &key, &full, &cached) {
            seeded += 1;
        }
    }
    save_index(&root, &index);
    info!(
        wads = seeded,
        mb = needed / (1024 * 1024),
        elapsed_ms = started.elapsed().as_millis(),
        root = %root.display(),
        "Game files prepared; matches use the prepared copies"
    );
    seeded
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
