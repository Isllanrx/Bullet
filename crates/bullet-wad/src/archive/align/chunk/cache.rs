use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;
use tracing::{debug, warn};

const CHUNK_MEMORY_BYTES: usize = 64 * 1024 * 1024;
const CHUNK_DISK_BYTES: u64 = 512 * 1024 * 1024;
const UNKNOWN: u64 = u64::MAX;

static SAVE_FAILURE_WARNED: AtomicBool = AtomicBool::new(false);
static PUT_SEQUENCE: AtomicU64 = AtomicU64::new(0);
static CHUNKS: OnceLock<Store> = OnceLock::new();

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Hit {
    Memory,
    Disk,
}

struct Memory {
    entries: HashMap<String, (u64, Vec<u8>)>,
    bytes: usize,
    tick: u64,
}

pub(super) struct Store {
    memory: Mutex<Memory>,
    memory_cap: usize,
    dir: OnceLock<PathBuf>,
    disk_bytes: AtomicU64,
    disk_cap: u64,
}

impl Store {
    pub(super) fn new(memory_cap: usize, disk_cap: u64) -> Self {
        Self {
            memory: Mutex::new(Memory {
                entries: HashMap::new(),
                bytes: 0,
                tick: 0,
            }),
            memory_cap,
            dir: OnceLock::new(),
            disk_bytes: AtomicU64::new(UNKNOWN),
            disk_cap,
        }
    }

    pub(super) fn set_dir(&self, dir: PathBuf) {
        if let Err(e) = std::fs::create_dir_all(&dir) {
            warn!(path = %dir.display(), error = %e, "Aligned chunk disk cache folder not created; aligned chunks are not kept across restarts");
        }
        let _ = self.dir.set(dir); // ignore-ok: the first caller sets the process-wide cache folder
    }

    pub(super) fn get(
        &self,
        name: &str,
        len: usize,
        accept: impl Fn(&[u8]) -> bool,
    ) -> Option<(Vec<u8>, Hit)> {
        if let Ok(mut memory) = self.memory.lock() {
            memory.tick += 1;
            let tick = memory.tick;
            if let Some((used, bytes)) = memory.entries.get_mut(name) {
                *used = tick;
                return Some((bytes.clone(), Hit::Memory));
            }
        }
        let path = self.dir.get()?.join(name);
        let stored = std::fs::metadata(&path).ok()?.len();
        let bytes = if stored == len as u64 {
            std::fs::read(&path).ok()?
        } else {
            Vec::new()
        };
        if bytes.len() != len || !accept(&bytes) {
            debug!(path = %path.display(), bytes = stored, expected = len, "Cached aligned bytes failed the size or content check; removed and rebuilt");
            let _ = std::fs::remove_file(&path); // ignore-ok: a rejected entry is rebuilt and rewritten below
            return None;
        }
        if let Ok(file) = std::fs::File::options().write(true).open(&path) {
            let _ = file.set_modified(SystemTime::now()); // ignore-ok: the access time only orders eviction
        }
        self.remember(name, &bytes);
        Some((bytes, Hit::Disk))
    }

    pub(super) fn put(&self, name: &str, bytes: &[u8]) {
        self.remember(name, bytes);
        let Some(dir) = self.dir.get() else {
            return;
        };
        let path = dir.join(name);
        let tmp = dir.join(tmp_name(name));
        let saved = std::fs::write(&tmp, bytes).and_then(|()| std::fs::rename(&tmp, &path));
        match saved {
            Ok(()) => self.account(dir, bytes.len() as u64),
            Err(e) => {
                if !SAVE_FAILURE_WARNED.swap(true, Ordering::Relaxed) {
                    warn!(path = %path.display(), error = %e, "Aligned chunk not saved to the disk cache; later save failures in this plan are not logged");
                }
            }
        }
    }

    fn remember(&self, name: &str, bytes: &[u8]) {
        if bytes.len() > self.memory_cap {
            return;
        }
        let Ok(mut memory) = self.memory.lock() else {
            return;
        };
        memory.tick += 1;
        let tick = memory.tick;
        if let Some((_, old)) = memory
            .entries
            .insert(name.to_owned(), (tick, bytes.to_vec()))
        {
            memory.bytes -= old.len();
        }
        memory.bytes += bytes.len();
        while memory.bytes > self.memory_cap {
            let Some(oldest) = memory
                .entries
                .iter()
                .min_by_key(|(_, (used, _))| *used)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            if let Some((_, gone)) = memory.entries.remove(&oldest) {
                memory.bytes -= gone.len();
            }
        }
    }

    fn account(&self, dir: &Path, added: u64) {
        let known = self.disk_bytes.load(Ordering::Relaxed);
        let total = if known == UNKNOWN {
            disk_usage(dir).0
        } else {
            known.saturating_add(added)
        };
        let total = if total > self.disk_cap {
            evict(dir, self.disk_cap - self.disk_cap / 4)
        } else {
            total
        };
        self.disk_bytes.store(total, Ordering::Relaxed);
    }

    #[cfg(test)]
    pub(super) fn forget_memory(&self) {
        if let Ok(mut memory) = self.memory.lock() {
            memory.entries.clear();
            memory.bytes = 0;
        }
    }

    #[cfg(test)]
    pub(super) fn memory_bytes(&self) -> usize {
        self.memory.lock().map_or(0, |m| m.bytes)
    }
}

fn disk_usage(dir: &Path) -> (u64, Vec<(SystemTime, u64, PathBuf)>) {
    let mut files = Vec::new();
    let mut total = 0u64;
    if let Ok(read) = std::fs::read_dir(dir) {
        for entry in read.flatten() {
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            total += meta.len();
            let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            files.push((modified, meta.len(), entry.path()));
        }
    }
    (total, files)
}

fn evict(dir: &Path, keep: u64) -> u64 {
    let (mut total, mut files) = disk_usage(dir);
    files.sort_by_key(|(modified, _, _)| *modified);
    let mut removed = 0usize;
    for (_, len, path) in files {
        if total <= keep {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            total -= len;
            removed += 1;
        }
    }
    debug!(dir = %dir.display(), removed, bytes = total, "Aligned chunk disk cache trimmed");
    total
}

pub(super) fn chunks() -> &'static Store {
    CHUNKS.get_or_init(|| Store::new(CHUNK_MEMORY_BYTES, CHUNK_DISK_BYTES))
}

pub(super) fn tmp_name(name: &str) -> String {
    let sequence = PUT_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    format!("{name}.{}.{sequence}.tmp", std::process::id())
}

pub(super) fn chunk_name(csz: usize, usz: usize, checksum: u64, content: u64) -> String {
    format!("{csz}_{usz}_{checksum:016x}_{content:016x}.zst")
}

pub fn rearm_cache_warnings() {
    SAVE_FAILURE_WARNED.store(false, Ordering::Relaxed);
}

pub fn set_large_chunk_cache_dir(dir: &Path) {
    chunks().set_dir(dir.join("wad_chunks_v1"));
    super::fit::load_warm_levels(&dir.join("wad_levels_v1.txt"));
}
