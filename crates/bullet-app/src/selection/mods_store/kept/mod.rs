mod content;

use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

pub use content::{Content, content_of};

const IN_USE_FOR: Duration = Duration::from_secs(120);
const KEPT_FOR: Duration = Duration::from_secs(600);
const KEPT_EXTRA: usize = 3;
pub(super) const ROOMY_FREE_BYTES: u64 = 4 * 1024 * 1024 * 1024;

static LAST_USED: Mutex<Vec<(PathBuf, Instant)>> = Mutex::new(Vec::new());

pub(super) fn note_used(folder: &Path) {
    let mut used = LAST_USED.lock().unwrap_or_else(PoisonError::into_inner);
    used.retain(|(path, at)| path != folder && at.elapsed() < KEPT_FOR);
    used.push((folder.to_path_buf(), Instant::now()));
}

fn ages_in(mods_dir: &Path) -> Vec<(String, Duration)> {
    let used = LAST_USED.lock().unwrap_or_else(PoisonError::into_inner);
    used.iter()
        .rev()
        .filter(|(path, _)| path.parent() == Some(mods_dir))
        .filter_map(|(path, at)| Some((path.file_name()?.to_str()?.to_owned(), at.elapsed())))
        .collect()
}

fn select(newest_first: &[(String, Duration)], keep: &[String], roomy: bool) -> Vec<String> {
    let mut kept = keep.to_vec();
    let mut extra = 0usize;
    for (name, age) in newest_first {
        if kept.contains(name) {
            continue;
        }
        if *age < IN_USE_FOR {
            kept.push(name.clone());
        } else if roomy && *age < KEPT_FOR && extra < KEPT_EXTRA {
            kept.push(name.clone());
            extra += 1;
        }
    }
    kept
}

pub(super) fn kept_in(mods_dir: &Path, keep: &[String], roomy: bool) -> Vec<String> {
    select(&ages_in(mods_dir), keep, roomy)
}

#[cfg(test)]
mod tests;
