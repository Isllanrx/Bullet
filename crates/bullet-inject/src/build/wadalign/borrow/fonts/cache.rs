use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

const FONT_RULES_REVISION: u32 = 1;

#[derive(Serialize, Deserialize)]
struct DiskFontCache {
    revision: u32,
    ui_path: String,
    len: u64,
    modified: u128,
    locales: Vec<String>,
    donors: Vec<(u64, String)>,
}

fn font_cache_file() -> Option<PathBuf> {
    let base = bullet_platform::paths::data_dir().ok()?;
    Some(base.join("cache").join("font_donors.json"))
}

pub(super) fn sorted_locales(locales: &HashSet<String>) -> Vec<String> {
    let mut list: Vec<String> = locales.iter().cloned().collect();
    list.sort();
    list
}

pub(super) fn read_disk_font_cache(
    ui_path: &Path,
    len: u64,
    modified: u128,
    locales: &[String],
) -> Option<HashMap<u64, String>> {
    let raw = std::fs::read_to_string(font_cache_file()?).ok()?;
    decode_font_cache(&raw, ui_path, len, modified, locales)
}

pub(super) fn decode_font_cache(
    raw: &str,
    ui_path: &Path,
    len: u64,
    modified: u128,
    locales: &[String],
) -> Option<HashMap<u64, String>> {
    let cached: DiskFontCache = serde_json::from_str(raw).ok()?;
    if cached.revision == FONT_RULES_REVISION
        && cached.ui_path == ui_path.to_string_lossy()
        && cached.len == len
        && cached.modified == modified
        && cached.locales == locales
    {
        return Some(cached.donors.into_iter().collect());
    }
    None
}

pub(super) fn write_disk_font_cache(
    ui_path: &Path,
    len: u64,
    modified: u128,
    locales: Vec<String>,
    donors: &HashMap<u64, String>,
) {
    let Some(path) = font_cache_file() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent); // ignore-ok: best-effort font donor disk cache
    }
    let payload = DiskFontCache {
        revision: FONT_RULES_REVISION,
        ui_path: ui_path.to_string_lossy().into_owned(),
        len,
        modified,
        locales,
        donors: donors.iter().map(|(&h, p)| (h, p.clone())).collect(),
    };
    if let Ok(json) = serde_json::to_vec(&payload) {
        let tmp = path.with_extension("tmp");
        if std::fs::write(&tmp, json).is_ok() && std::fs::rename(&tmp, &path).is_err() {
            let _ = std::fs::remove_file(&tmp); // ignore-ok: cleanup temp font cache
        }
    }
}
