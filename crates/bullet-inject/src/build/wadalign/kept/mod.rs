mod codec;
mod key;
#[cfg(test)]
mod room_tests;
#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use tracing::{debug, info, warn};

use super::patch::WadAlignPatch;

pub use key::{PlanKey, plan_key};

const EXTENSION: &str = "plan";
const PARTIAL: &str = "partial";
const CAP_BYTES: u64 = 1 << 30;
const FREE_MARGIN_BYTES: u64 = 2 << 30;
const SPARE_AGE: Duration = Duration::from_secs(10 * 365 * 24 * 60 * 60);

static FOLDER: OnceLock<PathBuf> = OnceLock::new();
static SERIAL: Mutex<()> = Mutex::new(());
static WRITE_WARNED: AtomicBool = AtomicBool::new(false);
static SKIP_WARNED: AtomicBool = AtomicBool::new(false);

pub fn keep_plans_in(dir: &Path) {
    let _ = FOLDER.set(dir.to_path_buf()); // ignore-ok: the first caller names the folder; later calls name the same one
}

#[must_use]
pub fn plans_folder() -> Option<&'static Path> {
    FOLDER.get().map(PathBuf::as_path)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kept {
    Written(u64),
    Present,
    Skipped(&'static str),
    Failed,
}

fn file_of(dir: &Path, key: PlanKey) -> PathBuf {
    dir.join(format!(
        "{:08x}-{:032x}.{EXTENSION}",
        key::epoch(),
        key.hash
    ))
}

fn set_used(path: &Path, used: SystemTime) -> std::io::Result<()> {
    std::fs::OpenOptions::new()
        .write(true)
        .open(path)
        .and_then(|file| file.set_modified(used))
}

fn touch(path: &Path) {
    if let Err(e) = set_used(path, SystemTime::now()) {
        debug!(plan = %path.display(), error = %e, "A kept plan's last-use time was not updated");
    }
}

#[must_use]
pub fn load(dir: &Path, key: PlanKey, game_dir: &Path) -> Option<WadAlignPatch> {
    let path = file_of(dir, key);
    if !path.is_file() {
        return None;
    }
    let started = Instant::now();
    match codec::read_plan(&path, key.hash, game_dir) {
        Ok(patch) => {
            touch(&path);
            debug!(
                plan = %path.display(),
                slots = patch.slot_count(),
                wads = patch.wads.len(),
                bytes = patch.byte_count(),
                elapsed_ms = started.elapsed().as_millis(),
                "A kept plan was read"
            );
            Some(patch)
        }
        Err(reason) => {
            warn!(
                plan = %path.display(),
                reason = %reason,
                "A kept plan could not be used; it is removed and the patch is planned again"
            );
            warn_not_removed(remove(&path).err().into_iter().collect());
            None
        }
    }
}

#[must_use]
pub fn is_kept(dir: &Path, key: PlanKey) -> bool {
    file_of(dir, key).is_file()
}

pub fn forget(dir: &Path, key: PlanKey) {
    let _serial = SERIAL.lock().unwrap_or_else(PoisonError::into_inner);
    warn_not_removed(remove(&file_of(dir, key)).err().into_iter().collect());
}

fn remove(path: &Path) -> Result<(), String> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(format!("{}: {e}", path.display()))
        }
        _ => Ok(()),
    }
}

fn warn_not_removed(errors: Vec<String>) {
    if let Some(first) = errors.first() {
        warn!(count = errors.len(), first_error = %first, "Kept plans could not be removed");
    }
}

fn make_room(
    dir: &Path,
    incoming: u64,
    cap: u64,
    free: Option<u64>,
    used_before: Option<SystemTime>,
) -> bool {
    let needed = incoming.saturating_add(FREE_MARGIN_BYTES);
    let fits = |total: u64, free: u64| total.saturating_add(incoming) <= cap && free >= needed;
    let mut free = free.unwrap_or(u64::MAX);
    let Ok(entries) = std::fs::read_dir(dir) else {
        return fits(0, free);
    };
    let mut errors = Vec::new();
    let mut stuck = 0u64;
    let current = format!("{:08x}-", key::epoch());
    let mut plans: Vec<(SystemTime, u64, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let extension = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default();
        if extension == PARTIAL || (extension == EXTENSION && !name.starts_with(&current)) {
            let len = entry.metadata().map_or(0, |meta| meta.len());
            match remove(&path) {
                Ok(()) => free = free.saturating_add(len),
                Err(e) => {
                    stuck = stuck.saturating_add(len);
                    errors.push(e);
                }
            }
        } else if extension == EXTENSION
            && let Ok(meta) = entry.metadata()
        {
            let used = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            plans.push((used, meta.len(), path));
        }
    }
    plans.sort();
    let mut total = stuck + plans.iter().map(|(_, len, _)| len).sum::<u64>();
    let may_go = |used: SystemTime| used_before.is_none_or(|before| used <= before);
    plans.retain(|(used, _, _)| may_go(*used));
    let reclaimable = plans.iter().map(|(_, len, _)| len).sum::<u64>();
    if !fits(
        total.saturating_sub(reclaimable),
        free.saturating_add(reclaimable),
    ) {
        warn_not_removed(errors);
        return false;
    }
    for (_, len, path) in plans {
        if fits(total, free) {
            break;
        }
        match remove(&path) {
            Ok(()) => {
                total = total.saturating_sub(len);
                free = free.saturating_add(len);
            }
            Err(e) => errors.push(e),
        }
    }
    warn_not_removed(errors);
    fits(total, free)
}

fn not_kept(reason: &'static str, size: u64) -> Kept {
    if !SKIP_WARNED.swap(true, Ordering::Relaxed) {
        warn!(
            reason,
            bytes = size,
            "A plan was not kept; every arm plans these mods again, later ones are not logged"
        );
    }
    Kept::Skipped(reason)
}

fn write(path: &Path, key: PlanKey, patch: &WadAlignPatch) -> std::io::Result<u64> {
    let partial = path.with_extension(PARTIAL);
    let written = std::fs::File::create(&partial)
        .and_then(|file| codec::write_plan(file, key.hash, patch))
        .and_then(|()| {
            let bytes = std::fs::metadata(&partial)?.len();
            std::fs::rename(&partial, path)?;
            Ok(bytes)
        });
    if written.is_err() {
        warn_not_removed(remove(&partial).err().into_iter().collect());
    }
    written
}

#[cfg(not(test))]
fn free_space(dir: &Path) -> Option<u64> {
    bullet_platform::fs::get_disk_free_space(dir).ok()
}

#[cfg(test)]
fn free_space(_dir: &Path) -> Option<u64> {
    None
}

pub fn store(dir: &Path, key: PlanKey, patch: &WadAlignPatch) -> Kept {
    store_ranked(dir, key, patch, false)
}

pub fn store_spare(dir: &Path, key: PlanKey, patch: &WadAlignPatch) -> Kept {
    store_ranked(dir, key, patch, true)
}

fn rank_last(path: &Path) -> std::io::Result<()> {
    let ranked = set_used(path, SystemTime::now() - SPARE_AGE);
    if ranked.is_err() {
        warn_not_removed(remove(path).err().into_iter().collect());
    }
    ranked
}

fn store_ranked(dir: &Path, key: PlanKey, patch: &WadAlignPatch, spare: bool) -> Kept {
    let _serial = SERIAL.lock().unwrap_or_else(PoisonError::into_inner);
    let path = file_of(dir, key);
    if path.is_file() {
        return Kept::Present;
    }
    if patch.is_empty() {
        return Kept::Skipped("empty");
    }
    let size = codec::encoded_len(patch);
    let refused = |reason: &'static str| {
        if spare {
            debug!(
                reason,
                bytes = size,
                "The plan of an unselected mod was not kept"
            );
            return Kept::Skipped(reason);
        }
        not_kept(reason, size)
    };
    if size > CAP_BYTES / 2 {
        return refused("too_large");
    }
    let started = Instant::now();
    if let Err(e) = std::fs::create_dir_all(dir) {
        return failed(dir, &e);
    }
    let used_before = spare.then(|| SystemTime::now() - SPARE_AGE / 2);
    if !make_room(dir, size, CAP_BYTES, free_space(dir), used_before) {
        return refused("disk_space");
    }
    let written = write(&path, key, patch).and_then(|bytes| {
        if spare {
            rank_last(&path)?;
        }
        Ok(bytes)
    });
    match written {
        Ok(bytes) => {
            info!(
                slots = patch.slot_count(),
                wads = patch.wads.len(),
                bytes,
                elapsed_ms = started.elapsed().as_millis(),
                spare,
                "The plan for these mods and this game version is kept; the next arm reuses it"
            );
            Kept::Written(bytes)
        }
        Err(e) => failed(dir, &e),
    }
}

fn failed(dir: &Path, error: &std::io::Error) -> Kept {
    if !WRITE_WARNED.swap(true, Ordering::Relaxed) {
        warn!(
            folder = %dir.display(),
            error = %error,
            "A plan could not be kept; every arm plans again until this folder can be written"
        );
    }
    Kept::Failed
}
