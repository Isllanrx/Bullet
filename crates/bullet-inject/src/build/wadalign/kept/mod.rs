mod codec;
mod key;
#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Instant, SystemTime};

use tracing::{debug, info, warn};

use super::patch::WadAlignPatch;

pub use key::{PlanKey, plan_key};

const EXTENSION: &str = "plan";
const PARTIAL: &str = "partial";
const CAP_BYTES: u64 = 1 << 30;
const FREE_MARGIN_BYTES: u64 = 2 << 30;

static FOLDER: OnceLock<PathBuf> = OnceLock::new();
static SERIAL: Mutex<()> = Mutex::new(());
static WRITE_WARNED: AtomicBool = AtomicBool::new(false);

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

fn touch(path: &Path) {
    let touched = std::fs::OpenOptions::new()
        .write(true)
        .open(path)
        .and_then(|file| file.set_modified(SystemTime::now()));
    if let Err(e) = touched {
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
            remove(&path);
            None
        }
    }
}

pub fn forget(dir: &Path, key: PlanKey) {
    let _serial = SERIAL.lock().unwrap_or_else(PoisonError::into_inner);
    remove(&file_of(dir, key));
}

fn remove(path: &Path) {
    if let Err(e) = std::fs::remove_file(path)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        warn!(plan = %path.display(), error = %e, "A kept plan could not be removed");
    }
}

fn make_room(dir: &Path, incoming: u64, cap: u64) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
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
            remove(&path);
        } else if extension == EXTENSION
            && let Ok(meta) = entry.metadata()
        {
            let used = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            plans.push((used, meta.len(), path));
        }
    }
    plans.sort();
    let mut total: u64 = plans.iter().map(|(_, len, _)| len).sum();
    for (_, len, path) in plans {
        if total.saturating_add(incoming) <= cap {
            break;
        }
        remove(&path);
        total = total.saturating_sub(len);
    }
}

fn write(
    path: &Path,
    key: PlanKey,
    patch: &WadAlignPatch,
    stop: &dyn Fn() -> bool,
) -> std::io::Result<Option<u64>> {
    let partial = path.with_extension(PARTIAL);
    let written = std::fs::File::create(&partial)
        .and_then(|file| codec::write_plan(file, key.hash, patch, stop))
        .and_then(|whole| {
            if !whole {
                return Ok(None);
            }
            let bytes = std::fs::metadata(&partial)?.len();
            std::fs::rename(&partial, path)?;
            Ok(Some(bytes))
        });
    if !matches!(written, Ok(Some(_))) {
        remove(&partial);
    }
    written
}

pub fn store(dir: &Path, key: PlanKey, patch: &WadAlignPatch) -> Kept {
    store_unless(dir, key, patch, &|| false)
}

pub fn store_unless(
    dir: &Path,
    key: PlanKey,
    patch: &WadAlignPatch,
    stop: &dyn Fn() -> bool,
) -> Kept {
    let _serial = SERIAL.lock().unwrap_or_else(PoisonError::into_inner);
    let path = file_of(dir, key);
    if path.is_file() {
        return Kept::Present;
    }
    if patch.is_empty() {
        return Kept::Skipped("empty");
    }
    if stop() {
        return Kept::Skipped("stopped");
    }
    let size = patch.byte_count();
    if size > CAP_BYTES / 2 {
        return Kept::Skipped("too_large");
    }
    let started = Instant::now();
    if let Err(e) = std::fs::create_dir_all(dir) {
        return failed(dir, &e);
    }
    if let Ok(free) = bullet_platform::fs::get_disk_free_space(dir)
        && free < size.saturating_add(FREE_MARGIN_BYTES)
    {
        return Kept::Skipped("disk_space");
    }
    make_room(dir, size, CAP_BYTES);
    match write(&path, key, patch, stop) {
        Ok(None) => Kept::Skipped("stopped"),
        Ok(Some(bytes)) => {
            info!(
                slots = patch.slot_count(),
                wads = patch.wads.len(),
                bytes,
                elapsed_ms = started.elapsed().as_millis(),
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
