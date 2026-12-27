use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use bullet_inject::mod_compat::{COMPAT_REVISION, files_under, mod_files};
use bullet_platform::fs::atomic_write;
use serde::{Deserialize, Serialize};
use tracing::warn;

const RECORD_FILE: &str = "mods_checked.json";

static RECORD_LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Verdict {
    pub(super) files: Option<String>,
    pub(super) dangling: Vec<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub(super) struct Record {
    game: Option<u64>,
    revision: u32,
    mods: BTreeMap<String, Verdict>,
}

fn record_file(mods_dir: &Path) -> PathBuf {
    mods_dir.with_file_name(RECORD_FILE)
}

impl Record {
    pub(super) fn load(mods_dir: &Path, game: Option<u64>) -> Self {
        let empty = Self {
            game,
            revision: COMPAT_REVISION,
            mods: BTreeMap::new(),
        };
        let path = record_file(mods_dir);
        let read = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice::<Self>(&bytes).map_err(|e| e.to_string()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return empty,
            Err(e) => Err(e.to_string()),
        };
        match read {
            Ok(record)
                if game.is_some() && record.game == game && record.revision == COMPAT_REVISION =>
            {
                record
            }
            Ok(_) => empty,
            Err(e) => {
                warn!(file = %path.display(), error = %e, "Record of checked custom mods unreadable; every mod is checked again");
                empty
            }
        }
    }

    pub(super) fn verdict_for(&self, name: &str, mod_dir: &Path) -> Option<Verdict> {
        let known = self.mods.get(name)?;
        (known.files.is_some() && known.files == files_stamp(mod_dir)).then(|| known.clone())
    }

    pub(super) fn remember(mods_dir: &Path, game: Option<u64>, checked: &BTreeMap<&str, Verdict>) {
        if game.is_none() || checked.values().all(|verdict| verdict.files.is_none()) {
            return;
        }
        let _guard = RECORD_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        let mut record = Self::load(mods_dir, game);
        for (name, verdict) in checked {
            record.mods.insert((*name).to_owned(), verdict.clone());
        }
        record
            .mods
            .retain(|name, verdict| verdict.files.is_some() && mods_dir.join(name).is_dir());
        let saved = serde_json::to_vec(&record)
            .map_err(|e| e.to_string())
            .and_then(|bytes| {
                atomic_write(&record_file(mods_dir), &bytes, false).map_err(|e| e.to_string())
            });
        if let Err(e) = saved {
            warn!(error = %e, "Record of checked custom mods not saved; they are checked again next time");
        }
    }
}

pub(super) fn files_stamp(mod_dir: &Path) -> Option<String> {
    let found = mod_files(mod_dir);
    if !found.unreadable.is_empty() {
        return None;
    }
    let mut hasher = std::hash::DefaultHasher::new();
    let mut files = 0usize;
    for wad in found.wads {
        let inside = if wad.is_dir() {
            files_under(&wad)
                .ok()?
                .into_iter()
                .map(|(_, p)| p)
                .collect()
        } else {
            vec![wad]
        };
        for path in inside {
            let meta = std::fs::metadata(&path).ok()?;
            path.strip_prefix(mod_dir).ok()?.hash(&mut hasher);
            meta.len().hash(&mut hasher);
            meta.modified().ok()?.hash(&mut hasher);
            files += 1;
        }
    }
    Some(format!("{files}:{:016x}", hasher.finish()))
}
