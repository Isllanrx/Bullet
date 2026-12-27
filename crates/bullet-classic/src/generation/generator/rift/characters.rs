use super::*;

#[must_use]
pub fn jade_characters(hashes_path: &Path, cache_path: &Path) -> BTreeSet<String> {
    let meta = match std::fs::metadata(hashes_path) {
        Ok(meta) => meta,
        Err(e) => {
            warn!(
                table = %hashes_path.display(),
                error = %e,
                "Game hash table unavailable; Rift Classic companion characters will be recovered from the champion bins"
            );
            return BTreeSet::new();
        }
    };
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    let fingerprint = format!("{}:{mtime}", meta.len());

    let cache = match read_character_cache(cache_path, &fingerprint) {
        Ok(characters) => {
            debug!(
                characters = characters.len(),
                "Rift Classic character index from cache"
            );
            return characters;
        }
        Err(miss) => miss,
    };
    let started = std::time::Instant::now();
    let characters = match scan_jade_characters(hashes_path) {
        Ok(characters) => characters,
        Err(e) => {
            warn!(
                table = %hashes_path.display(),
                error = %e,
                "Game hash table could not be read; Rift Classic companion characters will be recovered from the champion bins"
            );
            return BTreeSet::new();
        }
    };

    let fresh = CharacterCache::new(fingerprint, characters.clone());
    match serde_json::to_vec(&fresh) {
        Ok(bytes) => {
            if let Some(parent) = cache_path.parent() {
                if let Err(e) = std::fs::create_dir_all(parent) {
                    warn!(error = %e, "Rift Classic character cache folder unavailable; the next build scans again");
                }
            }
            if let Err(e) = std::fs::write(cache_path, bytes) {
                warn!(error = %e, "Rift Classic character index could not be cached; the next build scans again");
            }
        }
        Err(e) => debug!(error = %e, "Rift Classic character index could not be serialized"),
    }
    info!(
        characters = characters.len(),
        cache,
        elapsed_ms = super::reuse::ms_since(started),
        "Rift Classic characters indexed from the game hash table"
    );
    characters
}

#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) struct CharacterCache {
    #[serde(default)]
    revision: u32,
    source: String,
    characters: BTreeSet<String>,
}

const NAME_SCAN_REVISION: u32 = 1;

impl CharacterCache {
    pub(crate) fn new(source: String, characters: BTreeSet<String>) -> Self {
        Self {
            revision: NAME_SCAN_REVISION,
            source,
            characters,
        }
    }

    pub(crate) fn is_current(&self, source: &str) -> bool {
        self.revision == NAME_SCAN_REVISION && self.source == source
    }
}

fn read_character_cache(path: &Path, source: &str) -> Result<BTreeSet<String>, &'static str> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err("missing"),
        Err(_) => return Err("unreadable"),
    };
    let cached = serde_json::from_slice::<CharacterCache>(&bytes).map_err(|_| "corrupt")?;
    if cached.is_current(source) {
        Ok(cached.characters)
    } else {
        Err("stale")
    }
}

pub(crate) fn scan_jade_characters(hashes_path: &Path) -> std::io::Result<BTreeSet<String>> {
    use std::io::BufRead;

    const NEEDLE: &[u8] = b"data/characters/jade_";
    let file = std::fs::File::open(hashes_path)?;
    let mut reader = std::io::BufReader::with_capacity(1 << 20, file);
    let mut line = Vec::new();
    let mut found = BTreeSet::new();
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line)? == 0 {
            break;
        }
        let Some(start) = line.windows(NEEDLE.len()).position(|w| w == NEEDLE) else {
            continue;
        };
        let name_start = start + b"data/characters/".len();
        let name: Vec<u8> = line[name_start..]
            .iter()
            .copied()
            .take_while(|b| *b != b'/')
            .collect();

        let terminated = line.get(name_start + name.len()) == Some(&b'/');
        if terminated
            && name
                .iter()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_')
        {
            if let Ok(name) = String::from_utf8(name) {
                found.insert(name);
            }
        }
    }
    Ok(found)
}

pub(crate) fn wad_stamp(path: &Path) -> String {
    std::fs::metadata(path)
        .map(|meta| {
            let mtime = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_nanos());
            format!("{}:{mtime}", meta.len())
        })
        .unwrap_or_default()
}

pub(crate) fn character_names_in_bins(wad: &WadFile, alias: &str) -> (BTreeSet<String>, bool) {
    const MAX_BIN_BYTES: usize = 8 * 1024 * 1024;
    const NEEDLE: &[u8] = b"characters/";

    let mut found = BTreeSet::new();
    let mut unreadable = 0usize;
    let mut scanned = 0usize;
    let mut first_error = None;
    let mut on_disk: Vec<&bullet_wad::WadEntry> = wad
        .toc()
        .filter(|entry| entry.uncompressed_size <= MAX_BIN_BYTES)
        .collect();
    on_disk.sort_unstable_by_key(|entry| entry.offset);
    for hash in on_disk.into_iter().map(|entry| entry.path_hash) {
        match wad.read_prefix(hash, 4) {
            Ok(Some(head)) if head.starts_with(b"PROP") || head.starts_with(b"PTCH") => {}
            Ok(_) => continue,
            Err(e) => {
                unreadable += 1;
                first_error.get_or_insert(e.to_string());
                continue;
            }
        }
        let bytes = match wad.read(hash) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => continue,
            Err(e) => {
                unreadable += 1;
                first_error.get_or_insert(e.to_string());
                continue;
            }
        };
        if !(bytes.starts_with(b"PROP") || bytes.starts_with(b"PTCH")) {
            continue;
        }
        scanned += 1;
        let lower = bytes.to_ascii_lowercase();
        let mut from = 0;
        while let Some(pos) = lower[from..]
            .windows(NEEDLE.len())
            .position(|w| w == NEEDLE)
        {
            let name_start = from + pos + NEEDLE.len();
            let name: Vec<u8> = lower[name_start..]
                .iter()
                .copied()
                .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
                .collect();
            if !name.is_empty() && lower.get(name_start + name.len()) == Some(&b'/') {
                if let Ok(name) = String::from_utf8(name) {
                    found.insert(name);
                }
            }
            from = name_start;
        }
    }
    if unreadable > 0 {
        warn!(
            alias,
            unreadable,
            scanned,
            error = first_error.as_deref().unwrap_or_default(),
            "Some entries of the champion WAD could not be read while looking for character names"
        );
    } else if found.is_empty() {
        warn!(
            alias,
            scanned, "No character names found in the champion WAD's bins"
        );
    }
    let complete = unreadable == 0 && !found.is_empty();
    (found, complete)
}

pub(crate) fn cached_names(
    cache_path: &Path,
    stamp: &str,
    alias: &str,
    ahead_of_time: bool,
    scan: impl FnOnce() -> (BTreeSet<String>, bool),
) -> BTreeSet<String> {
    let cache = if stamp.is_empty() {
        "no_stamp"
    } else {
        match read_character_cache(cache_path, stamp) {
            Ok(characters) => {
                debug!(
                    alias,
                    characters = characters.len(),
                    "Character names from the bin-scan cache"
                );
                return characters;
            }
            Err(miss) => miss,
        }
    };

    let started = std::time::Instant::now();
    let (characters, complete) = scan();
    if ahead_of_time {
        debug!(
            alias,
            names = ?characters,
            cache,
            elapsed_ms = started.elapsed().as_millis(),
            "Character names indexed ahead of champion select"
        );
    } else {
        info!(
            alias,
            names = ?characters,
            cache,
            elapsed_ms = started.elapsed().as_millis(),
            "Character names recovered from the champion's bins"
        );
    }
    if !stamp.is_empty() && complete {
        let cache = CharacterCache::new(stamp.to_owned(), characters.clone());
        match serde_json::to_vec(&cache) {
            Ok(bytes) => {
                if let Some(parent) = cache_path.parent() {
                    if let Err(e) = std::fs::create_dir_all(parent) {
                        warn!(alias, error = %e, "Bin-scan cache folder unavailable; the next build scans again");
                    }
                }
                if let Err(e) = std::fs::write(cache_path, bytes) {
                    warn!(alias, error = %e, "Bin-scan cache not written; the next build scans again");
                }
            }
            Err(e) => debug!(error = %e, "Bin-scan cache not serialized"),
        }
    }
    characters
}
