use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::UNIX_EPOCH;

use bullet_wad::wad::WadFile;
use tracing::debug;

use super::{Strategy, records, rst};

struct CachedTable {
    path: PathBuf,
    len: u64,
    modified: u64,
    bytes: Arc<Vec<u8>>,
}

static TABLE_CACHE: Mutex<Option<CachedTable>> = Mutex::new(None);

#[must_use]
pub fn client_locale(game_dir: &Path) -> Option<String> {
    let install = game_dir.parent()?;
    let candidates = [
        install.join("Config").join("LeagueClientSettings.yaml"),
        install
            .join("LeagueClient")
            .join("Config")
            .join("LeagueClientSettings.yaml"),
    ];
    let Some(text) = candidates
        .iter()
        .find_map(|p| std::fs::read_to_string(p).ok())
    else {
        debug!(install = %install.display(), "Client settings not readable; the client locale is unknown");
        return None;
    };
    let mut in_globals = false;
    let mut globals_indent = 0usize;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let indent = line
            .bytes()
            .take_while(|&b| b == b' ' || b == b'\t')
            .count();
        if !in_globals {
            if trimmed == "globals:" {
                in_globals = true;
                globals_indent = indent;
            }
            continue;
        }
        if indent <= globals_indent {
            break;
        }
        if let Some(rest) = trimmed.strip_prefix("locale:") {
            let val = rest.trim().trim_matches('"').trim_matches('\'');
            let bytes = val.as_bytes();
            if bytes.len() == 5
                && bytes[2] == b'_'
                && bytes[0].is_ascii_alphabetic()
                && bytes[1].is_ascii_alphabetic()
                && bytes[3].is_ascii_alphabetic()
                && bytes[4].is_ascii_alphabetic()
            {
                return Some(val.to_owned());
            }
        }
    }
    None
}

#[must_use]
pub fn language_wad(game_dir: &Path) -> Option<PathBuf> {
    let wads = records::language_wads(game_dir);
    if let Some(locale) = client_locale(game_dir) {
        let target = format!("global.{}.wad.client", locale.to_ascii_lowercase());
        if let Some(found) = wads.iter().find(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case(&target))
        }) {
            return Some(found.clone());
        }
    }
    if wads.len() == 1 {
        return wads.into_iter().next();
    }
    None
}

#[must_use]
pub fn strategy_for(game_dir: &Path) -> Strategy {
    if language_wad(game_dir).is_some() {
        Strategy::LooseTable
    } else {
        Strategy::Unsupported
    }
}

pub(super) fn read_table_cached(wad_path: &Path) -> Result<(Arc<Vec<u8>>, bool), String> {
    let meta = std::fs::metadata(wad_path).map_err(|e| e.to_string())?;
    let len = meta.len();
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs());

    if let Ok(guard) = TABLE_CACHE.lock()
        && let Some(cached) = guard.as_ref()
        && cached.path == wad_path
        && cached.len == len
        && cached.modified == modified
    {
        return Ok((Arc::clone(&cached.bytes), true));
    }

    let wad = WadFile::open(wad_path).map_err(|e| e.to_string())?;
    let raw = wad
        .read(rst::table_hash())
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "lol.stringtable is not in the archive".to_owned())?;
    let arc = Arc::new(raw);
    if let Ok(mut guard) = TABLE_CACHE.lock() {
        *guard = Some(CachedTable {
            path: wad_path.to_path_buf(),
            len,
            modified,
            bytes: Arc::clone(&arc),
        });
    }
    Ok((arc, false))
}
