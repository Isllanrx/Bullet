use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, OnceLock, PoisonError};
use std::time::Instant;

use serde_json::Value;
use tracing::{debug, warn};

use super::characters::wad_stamp;

static BUILDING: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());
static FREED: Condvar = Condvar::new();
const SLOW_CLAIM_MS: u64 = 500;

pub(crate) struct Claim {
    dir: PathBuf,
    pub(crate) waited_ms: u64,
}

impl Claim {
    pub(crate) fn wait_for(dir: &Path) -> Self {
        let started = Instant::now();
        let mut building = BUILDING.lock().unwrap_or_else(PoisonError::into_inner);
        let contended = building.contains(dir);
        while building.contains(dir) {
            building = FREED.wait(building).unwrap_or_else(PoisonError::into_inner);
        }
        building.insert(dir.to_path_buf());
        drop(building);
        let waited_ms = ms_since(started);
        if contended && waited_ms > SLOW_CLAIM_MS {
            warn!(folder = %dir.display(), waited_ms, "Waited for another build of the same generated skin");
        } else if contended {
            debug!(folder = %dir.display(), waited_ms, "Waited for another build of the same generated skin");
        }
        Self {
            dir: dir.to_path_buf(),
            waited_ms,
        }
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        BUILDING
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.dir);
        FREED.notify_all();
    }
}

pub(crate) fn ms_since(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

pub(crate) fn generator_stamp() -> &'static str {
    static STAMP: OnceLock<String> = OnceLock::new();
    STAMP.get_or_init(|| {
        let exe = match std::env::current_exe().map(|path| wad_stamp(&path)) {
            Ok(stamp) if !stamp.is_empty() => stamp,
            other => {
                warn!(
                    error = ?other.err().map(|e| e.to_string()),
                    "Bullet's own build stamp unavailable; generated skins are reused across rebuilds of this version"
                );
                String::new()
            }
        };
        format!("{}+{exe}", env!("CARGO_PKG_VERSION"))
    })
}

pub(crate) fn stale_reason(dir: &Path, key: &Value) -> Option<String> {
    let bytes = match std::fs::read(dir.join("META").join("manifest.json")) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Some("no_manifest".into()),
        Err(e) => return Some(format!("manifest_unreadable: {e}")),
    };
    let Ok(Value::Object(manifest)) = serde_json::from_slice::<Value>(&bytes) else {
        return Some("manifest_corrupt".into());
    };
    if !dir.join("WAD").is_dir() {
        return Some("no_wad_folder".into());
    }
    let Some(key) = key.as_object() else {
        return Some("key_not_object".into());
    };
    key.iter()
        .find(|(k, v)| manifest.get(*k) != Some(*v))
        .map(|(k, _)| format!("{k}_changed"))
}

pub(crate) fn tree_size(dir: &Path) -> (usize, u64) {
    let mut files = 0;
    let mut bytes = 0;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            match entry.metadata() {
                Ok(meta) if meta.is_dir() => stack.push(entry.path()),
                Ok(meta) => {
                    files += 1;
                    bytes += meta.len();
                }
                Err(_) => {}
            }
        }
    }
    (files, bytes)
}
