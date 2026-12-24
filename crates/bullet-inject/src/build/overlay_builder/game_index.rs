use std::io::Read;

use super::*;

struct CachedIndex {
    fingerprint: u64,
    index: Arc<GameIndexMap>,
}

static GAME_INDEX_CACHE: Mutex<BTreeMap<PathBuf, CachedIndex>> = Mutex::new(BTreeMap::new());

static INDEX_CACHE_FILE: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

const INDEX_CACHE_MAGIC: &[u8; 8] = b"BIDX0002";

pub fn persist_game_index_in(dir: &Path) {
    let _ = INDEX_CACHE_FILE.set(dir.join("game_index.bin")); // ignore-ok: the first caller decides where the index lives for the whole run
}

static PREWARM_RUNNING: AtomicBool = AtomicBool::new(false);

static POISON_WARNED: AtomicBool = AtomicBool::new(false);

fn lock_cache() -> std::sync::MutexGuard<'static, BTreeMap<PathBuf, CachedIndex>> {
    GAME_INDEX_CACHE.lock().unwrap_or_else(|poisoned| {
        if !POISON_WARNED.swap(true, Ordering::Relaxed) {
            warn!("Game WAD index cache lock was poisoned by a panic; its contents are reused");
        }
        poisoned.into_inner()
    })
}

pub fn get_or_index_game(game_dir: &Path) -> Result<Arc<GameIndexMap>, InjectError> {
    let started = Instant::now();
    let mut files = Vec::new();
    let unlisted = collect_game_wads(&game_dir.join("DATA").join("FINAL"), &mut files);
    if let Some(first) = unlisted.first() {
        warn!(
            game = %game_dir.display(),
            unlisted = unlisted.len(),
            first_error = %first,
            "Game folders could not be listed; their WADs are left out of the overlay index"
        );
    }
    files.sort();
    let fingerprint = files_fingerprint(game_dir, &files);
    let key = game_dir
        .canonicalize()
        .unwrap_or_else(|_| game_dir.to_path_buf());

    {
        let cache = lock_cache();
        if let Some(cached) = cache.get(&key) {
            if cached.fingerprint == fingerprint {
                return Ok(Arc::clone(&cached.index));
            }
            debug!(game = %game_dir.display(), "Game WAD files changed since they were indexed");
        }
    }
    let saved = INDEX_CACHE_FILE.get();
    let loaded = saved.map_or(Err("index_not_persisted"), |file| {
        load_index_or_reason(file, fingerprint, game_dir)
    });
    let index = match loaded {
        Ok(index) => {
            debug!(
                wads = index.len(),
                elapsed_ms = ms(started),
                "Game WAD index loaded from disk"
            );
            Arc::new(index)
        }
        Err(reason) => {
            let file_count = files.len();
            let (index, unreadable) = index_game(game_dir, files)?;
            info!(
                reason,
                files = file_count,
                wads = index.len(),
                elapsed_ms = ms(started),
                "Game WADs indexed"
            );
            if unreadable > 0 || !unlisted.is_empty() {
                crate::wadalign::stats::failed(crate::wadalign::stats::Failure::GameRead);
                return Ok(Arc::new(index));
            }
            if let Some(file) = saved {
                store_index(file, fingerprint, &index);
            }
            Arc::new(index)
        }
    };
    let mut cache = lock_cache();
    cache.insert(
        key,
        CachedIndex {
            fingerprint,
            index: Arc::clone(&index),
        },
    );
    Ok(index)
}

pub(super) fn files_fingerprint(game_dir: &Path, files: &[PathBuf]) -> u64 {
    let mut hasher = xxhash_rust::xxh3::Xxh3::new();
    for file in files {
        for part in file.strip_prefix(game_dir).unwrap_or(file).components() {
            hasher.update(part.as_os_str().to_string_lossy().as_bytes());
            hasher.update(b"/");
        }
        let (len, modified) = std::fs::metadata(file).map_or((u64::MAX, 0), |meta| {
            let modified = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_nanos());
            (meta.len(), modified)
        });
        hasher.update(&len.to_le_bytes());
        hasher.update(&modified.to_le_bytes());
    }
    hasher.digest()
}

fn ms(since: Instant) -> u64 {
    u64::try_from(since.elapsed().as_millis()).unwrap_or(u64::MAX)
}

pub(super) fn store_index(file: &Path, fingerprint: u64, index: &GameIndexMap) {
    let started = Instant::now();
    let mut out = INDEX_CACHE_MAGIC.to_vec();
    out.extend_from_slice(&fingerprint.to_le_bytes());
    out.extend_from_slice(&(index.len() as u64).to_le_bytes());
    for (mount, wad) in index {
        let relpath = wad.relpath.to_string_lossy();
        for text in [mount.as_str(), relpath.as_ref()] {
            out.extend_from_slice(&(text.len() as u64).to_le_bytes());
            out.extend_from_slice(text.as_bytes());
        }
        out.extend_from_slice(&(wad.names.len() as u64).to_le_bytes());
        for name in &wad.names {
            out.extend_from_slice(&name.to_le_bytes());
        }
    }
    match bullet_platform::fs::atomic_write(file, &out, false) {
        Ok(()) => {
            debug!(file = %file.display(), bytes = out.len(), elapsed_ms = ms(started), "Game WAD index saved for the next start")
        }
        Err(e) => {
            warn!(file = %file.display(), error = %e, elapsed_ms = ms(started), "Game WAD index not saved; the next start indexes again")
        }
    }
}

#[cfg(test)]
pub(super) fn load_index(file: &Path, fingerprint: u64, game_dir: &Path) -> Option<GameIndexMap> {
    load_index_or_reason(file, fingerprint, game_dir).ok()
}

fn load_index_or_reason(
    file: &Path,
    fingerprint: u64,
    game_dir: &Path,
) -> Result<GameIndexMap, &'static str> {
    let bytes = match std::fs::read(file) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err("no_saved_index"),
        Err(e) => {
            debug!(file = %file.display(), error = %e, "Saved game WAD index unreadable");
            return Err("saved_index_unreadable");
        }
    };
    parse_index(&bytes, fingerprint, game_dir).ok_or_else(|| {
        let same_format = bytes.get(..8) == Some(INDEX_CACHE_MAGIC.as_slice());
        let same_game = bytes.get(8..16) == Some(fingerprint.to_le_bytes().as_slice());
        if same_format && !same_game {
            "game_wads_changed"
        } else {
            "saved_index_corrupt"
        }
    })
}

struct IndexReader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> IndexReader<'a> {
    fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let slice = self.bytes.get(self.at..self.at.checked_add(len)?)?;
        self.at += len;
        Some(slice)
    }

    fn number(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }

    fn count(&mut self) -> Option<usize> {
        usize::try_from(self.number()?).ok()
    }

    fn text(&mut self) -> Option<String> {
        let len = self.count()?;
        String::from_utf8(self.take(len)?.to_vec()).ok()
    }
}

pub(super) fn parse_index(bytes: &[u8], fingerprint: u64, game_dir: &Path) -> Option<GameIndexMap> {
    let mut reader = IndexReader { bytes, at: 0 };
    if reader.take(8)? != INDEX_CACHE_MAGIC || reader.number()? != fingerprint {
        return None;
    }
    let mut index = BTreeMap::new();
    for _ in 0..reader.count()? {
        let mount = reader.text()?;
        let relpath = PathBuf::from(reader.text()?);
        let count = reader.count()?;
        let names = reader
            .take(count.checked_mul(8)?)?
            .chunks_exact(8)
            .map(|chunk| chunk.try_into().ok().map(u64::from_le_bytes))
            .collect::<Option<Vec<u64>>>()?;
        let path = game_dir.join(&relpath);
        index.insert(
            mount,
            GameWad {
                relpath,
                path,
                names,
            },
        );
    }
    (reader.at == bytes.len()).then_some(index)
}

pub fn prewarm_game_index(game_dir: &Path) {
    if PREWARM_RUNNING.swap(true, Ordering::AcqRel) {
        return;
    }
    struct PrewarmDone;
    impl Drop for PrewarmDone {
        fn drop(&mut self) {
            PREWARM_RUNNING.store(false, Ordering::Release);
        }
    }
    let dir = game_dir.to_path_buf();
    let spawned = std::thread::Builder::new()
        .name("bullet-index-prewarm".into())
        .spawn(move || {
            let _done = PrewarmDone;
            let started = Instant::now();
            match get_or_index_game(&dir) {
                Ok(index) => debug!(
                    wads = index.len(),
                    elapsed_ms = started.elapsed().as_millis(),
                    "Game WAD index ready"
                ),
                Err(e) => {
                    debug!(error = %e, "Game WAD index not prewarmed; the build will index on demand")
                }
            }
        });
    if let Err(e) = spawned {
        PREWARM_RUNNING.store(false, Ordering::Release);
        debug!(error = %e, "Game WAD index prewarm thread not started; the build will index on demand");
    }
}

const READ_AHEAD_BLOCK: usize = 1 << 20;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ReadAhead {
    pub files: usize,
    pub bytes: u64,
}

pub fn read_wads_ahead(
    game_dir: &Path,
    names: &[u64],
    stop: &dyn Fn() -> bool,
) -> Result<ReadAhead, InjectError> {
    let game = get_or_index_game(game_dir)?;
    let mut done = ReadAhead::default();
    let mut block = vec![0u8; READ_AHEAD_BLOCK];
    for wad in game.values() {
        if is_map(wad) || !names.iter().any(|name| wad.contains(*name)) {
            continue;
        }
        let unread = |e: std::io::Error| {
            InjectError::Overlay(format!("could not read '{}': {e}", wad.path.display()))
        };
        let mut file = std::fs::File::open(&wad.path).map_err(unread)?;
        loop {
            if stop() {
                return Err(InjectError::Cancelled);
            }
            let read = file.read(&mut block).map_err(unread)?;
            if read == 0 {
                break;
            }
            done.bytes += read as u64;
        }
        done.files += 1;
    }
    Ok(done)
}

pub(super) fn index_game(
    game_dir: &Path,
    files: Vec<PathBuf>,
) -> Result<(GameIndexMap, usize), InjectError> {
    let mut index = BTreeMap::new();
    let mut skipped = 0usize;
    let mut unreadable = 0usize;
    let mut first_error: Option<String> = None;
    for path in files {
        let Some(file_name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let wad = match WadFile::open_toc_only(&path) {
            Ok(wad) if wad.minor() == 4 => wad,
            Ok(_) => {
                skipped += 1;
                continue;
            }
            Err(e) => {
                unreadable += 1;
                first_error.get_or_insert_with(|| format!("{}: {e}", path.display()));
                continue;
            }
        };
        let mut names: Vec<u64> = wad.toc().map(|e| e.path_hash).collect();
        names.sort_unstable();
        let relpath = path.strip_prefix(game_dir).unwrap_or(&path).to_path_buf();
        index.insert(
            mount_name(file_name),
            GameWad {
                relpath,
                path: path.clone(),
                names,
            },
        );
    }
    if skipped > 0 || unreadable > 0 {
        warn!(
            skipped,
            unreadable,
            first_error = first_error.as_deref().unwrap_or_default(),
            "Game WADs left out of the overlay index (unreadable or not v3.4); an index with unreadable WADs is not kept"
        );
    }
    Ok((index, unreadable))
}

pub(super) fn collect_game_wads(dir: &Path, out: &mut Vec<PathBuf>) -> Vec<String> {
    let mut unlisted = Vec::new();
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return unlisted,
        Err(e) => {
            unlisted.push(format!("{}: {e}", dir.display()));
            return unlisted;
        }
    };
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(e) => {
                unlisted.push(format!("{}: {e}", dir.display()));
                continue;
            }
        };
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => {
                if !(name.ends_with(".wad") || name.ends_with(".wad.client")) {
                    unlisted.extend(collect_game_wads(&path, out));
                }
            }
            Ok(kind) if kind.is_file() && name.ends_with(".wad.client") => out.push(path),
            Ok(_) => {}
            Err(e) => unlisted.push(format!("{}: {e}", path.display())),
        }
    }
    unlisted
}

pub(super) fn subchunk_toc_hash(relpath: &Path) -> u64 {
    wad_path_hash(
        &relpath
            .with_extension("SubChunkTOC")
            .to_string_lossy()
            .replace('\\', "/"),
    )
}
