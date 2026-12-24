mod cache;

use crate::build::wadalign::host_index::{HostIndex, HostSlot};
use crate::build::wadalign::stats;
use bullet_wad::align::holds_patch;
use bullet_wad::hash::wad_path_hash;
use bullet_wad::prop::tree::{self, Value};
use bullet_wad::prop::{FIELD_STRING, parse_prop_file};
use bullet_wad::{CompressionType, WadFile};
use cache::{read_disk_font_cache, sorted_locales, write_disk_font_cache};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::UNIX_EPOCH;
use tracing::{debug, info, warn};

type CachedFonts = (PathBuf, u64, u128, Vec<String>, HashMap<u64, String>);

static FONT_DONOR_CACHE: OnceLock<Mutex<Option<CachedFonts>>> = OnceLock::new();

fn ui_stamp(path: &Path) -> Option<(u64, u128)> {
    let meta = std::fs::metadata(path).ok()?;
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    Some((meta.len(), modified))
}

const FONTS_BIN_PATH: &str = "ux/fonts";
const UI_MOUNT: &str = "ui";
const BOOTSTRAP_MOUNT: &str = "bootstrap.windows";

const fn fnv1a(name: &[u8]) -> u32 {
    let mut hash: u32 = 0x811c_9dc5;
    let mut i = 0;
    while i < name.len() {
        hash ^= name[i].to_ascii_lowercase() as u32;
        hash = hash.wrapping_mul(0x0100_0193);
        i += 1;
    }
    hash
}

const LOCALE_TYPES_FIELD: u32 = fnv1a(b"localeTypes");
const LOCALE_NAME_FIELD: u32 = fnv1a(b"localeName");

#[must_use]
pub fn extract_locale_from_wad_name(name: &str) -> Option<String> {
    let lower = name.to_ascii_lowercase();
    let stem = lower.strip_suffix(".wad.client")?;
    let (_, candidate) = stem.rsplit_once('.')?;
    let bytes = candidate.as_bytes();
    if bytes.len() == 5
        && bytes[0].is_ascii_alphabetic()
        && bytes[1].is_ascii_alphabetic()
        && bytes[2] == b'_'
        && bytes[3].is_ascii_alphabetic()
        && bytes[4].is_ascii_alphabetic()
    {
        return Some(candidate.to_owned());
    }
    None
}

#[must_use]
pub fn client_locales(game_dir: &Path) -> HashSet<String> {
    let mut locales = HashSet::new();
    let root = game_dir.join("DATA").join("FINAL");
    collect_locales(&root, 0, &mut locales);
    locales
}

fn collect_locales(dir: &Path, depth: usize, out: &mut HashSet<String>) {
    if depth > 3 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_locales(&path, depth + 1, out);
        } else if let Some(name) = path.file_name().and_then(|n| n.to_str())
            && let Some(locale) = extract_locale_from_wad_name(name)
        {
            out.insert(locale);
        }
    }
}

fn is_font_file(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.ends_with(".ttf") || lower.ends_with(".otf") || lower.ends_with(".ttc")
}

fn string_value(value: &Value) -> Option<String> {
    let Value::Raw { kind, bytes } = value else {
        return None;
    };
    if *kind != FIELD_STRING || bytes.len() < 2 {
        return None;
    }
    let len = usize::from(u16::from_le_bytes([bytes[0], bytes[1]]));
    let raw = bytes.get(2..2 + len)?;
    Some(String::from_utf8_lossy(raw).into_owned())
}

fn collect_font_strings(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::Raw { .. } => {
            if let Some(text) = string_value(value)
                && is_font_file(&text)
            {
                out.push(text);
            }
        }
        Value::List { items, .. } => {
            for item in items {
                collect_font_strings(item, out);
            }
        }
        Value::Struct { fields, .. } => {
            for field in fields {
                collect_font_strings(&field.value, out);
            }
        }
        Value::Optional {
            value: Some(inner), ..
        } => {
            collect_font_strings(inner, out);
        }
        Value::Optional { value: None, .. } => {}
        Value::Map { entries, .. } => {
            for (k, v) in entries {
                collect_font_strings(k, out);
                collect_font_strings(v, out);
            }
        }
    }
}

fn body_mentions_font(body: &[u8]) -> bool {
    let lower: Vec<u8> = body.iter().map(u8::to_ascii_lowercase).collect();
    lower
        .windows(4)
        .any(|w| w == b".ttf" || w == b".otf" || w == b".ttc")
}

#[must_use]
pub fn other_language_fonts(ux_fonts_bin: &[u8], locales: &HashSet<String>) -> Vec<String> {
    if locales.is_empty() {
        return Vec::new();
    }
    let Ok(file) = parse_prop_file(ux_fonts_bin) else {
        return Vec::new();
    };
    let mut used: HashSet<String> = HashSet::new();
    let mut others: HashMap<String, String> = HashMap::new();
    for entry in &file.entries {
        if !body_mentions_font(&entry.body) {
            continue;
        }
        let Ok(fields) = tree::parse_fields(&entry.body) else {
            continue;
        };
        for field in &fields {
            if field.name == LOCALE_TYPES_FIELD {
                if let Some(items) = field.value.items() {
                    for item in items {
                        let mut named = Vec::new();
                        collect_font_strings(item, &mut named);
                        let locale = item
                            .fields()
                            .and_then(|fs| tree::field(fs, LOCALE_NAME_FIELD))
                            .and_then(string_value)
                            .map(|s| s.to_ascii_lowercase());
                        if let Some(lang) = locale
                            && !locales.contains(&lang)
                        {
                            for font in named {
                                others.entry(font.to_ascii_lowercase()).or_insert(font);
                            }
                        } else {
                            for font in named {
                                used.insert(font.to_ascii_lowercase());
                            }
                        }
                    }
                } else {
                    let mut named = Vec::new();
                    collect_font_strings(&field.value, &mut named);
                    for font in named {
                        used.insert(font.to_ascii_lowercase());
                    }
                }
            } else {
                let mut named = Vec::new();
                collect_font_strings(&field.value, &mut named);
                for font in named {
                    used.insert(font.to_ascii_lowercase());
                }
            }
        }
    }
    let mut eligible: Vec<String> = others
        .into_iter()
        .filter(|(lower, _)| !used.contains(lower))
        .map(|(_, original)| original)
        .collect();
    eligible.sort();
    eligible
}

fn unread(wad: &Path, error: &dyn std::fmt::Display) {
    if stats::failed(stats::Failure::GameRead) {
        warn!(wad = %wad.display(), error = %error, "A game archive could not be read; no font of another language lends its space this time");
    }
}

fn read_clean_ux_fonts(ui_wad_path: &Path) -> Option<Vec<u8>> {
    let wad = WadFile::open(ui_wad_path)
        .map_err(|e| unread(ui_wad_path, &e))
        .ok()?;
    let hash = wad_path_hash(FONTS_BIN_PATH);
    let entry = wad.entry(hash)?;
    if entry.compression != CompressionType::Zstd || entry.subchunk_count != 0 {
        return None;
    }
    let raw = wad
        .read_raw(entry)
        .map_err(|e| unread(ui_wad_path, &e))
        .ok()?;
    if holds_patch(&raw) {
        return None;
    }
    zstd::decode_all(&raw[..]).ok()
}

fn bootstrap_twin_matches(
    boot_wad: Option<&WadFile>,
    boot_shared: &HashSet<usize>,
    slot: &HostSlot,
) -> bool {
    let Some(wad) = boot_wad else {
        return true;
    };
    let Some(entry) = wad.entry(slot.path_hash) else {
        return true;
    };
    entry.subchunk_count == 0
        && entry.compression == CompressionType::Zstd
        && entry.compressed_size == slot.spec.csz
        && entry.uncompressed_size == slot.spec.usz
        && entry.checksum == slot.spec.checksum
        && !boot_shared.contains(&entry.offset)
}

fn shared_offsets(wad: &WadFile) -> HashSet<usize> {
    let mut counts: HashMap<usize, u32> = HashMap::new();
    for entry in wad.toc() {
        *counts.entry(entry.offset).or_default() += 1;
    }
    counts
        .into_iter()
        .filter(|(_, count)| *count > 1)
        .map(|(offset, _)| offset)
        .collect()
}

fn wad_path_for_mount(hosts: &HostIndex, mount: &str) -> Option<PathBuf> {
    hosts
        .get(mount)
        .and_then(|slots| slots.first())
        .map(|slot| slot.wad_path.clone())
}

#[must_use]
pub fn discover_font_donors(game_dir: &Path, hosts: &HostIndex) -> HashMap<u64, String> {
    let locales = client_locales(game_dir);
    if locales.is_empty() {
        debug!("No client locale WADs found; font donor pool disabled");
        return HashMap::new();
    }
    let Some(ui_path) = wad_path_for_mount(hosts, UI_MOUNT) else {
        return HashMap::new();
    };
    let stamp = ui_stamp(&ui_path);
    let loc_list = sorted_locales(&locales);
    if let Some((len, modified)) = stamp {
        if let Ok(guard) = FONT_DONOR_CACHE.get_or_init(|| Mutex::new(None)).lock()
            && let Some((c_path, c_len, c_mod, c_locales, cached)) = guard.as_ref()
            && *c_path == ui_path
            && *c_len == len
            && *c_mod == modified
            && *c_locales == loc_list
        {
            return cached.clone();
        }
        if let Some(cached) = read_disk_font_cache(&ui_path, len, modified, &loc_list) {
            if let Ok(mut guard) = FONT_DONOR_CACHE.get_or_init(|| Mutex::new(None)).lock() {
                *guard = Some((ui_path, len, modified, loc_list, cached.clone()));
            }
            return cached;
        }
    }
    let Some(ux_fonts) = read_clean_ux_fonts(&ui_path) else {
        debug!(wad = %ui_path.display(), "ux/fonts missing or patched in UI.wad.client; font donor pool disabled");
        return HashMap::new();
    };
    let candidates = other_language_fonts(&ux_fonts, &locales);
    if candidates.is_empty() {
        return HashMap::new();
    }
    let ui_slots: HashMap<u64, &HostSlot> = hosts
        .get(UI_MOUNT)
        .into_iter()
        .flatten()
        .filter(|s| !s.shared && s.spec.kind == CompressionType::Zstd)
        .map(|s| (s.path_hash, s))
        .collect();
    let Ok(boot_wad) = wad_path_for_mount(hosts, BOOTSTRAP_MOUNT)
        .map(|path| WadFile::open_toc_only(&path).map_err(|e| unread(&path, &e)))
        .transpose()
    else {
        return HashMap::new();
    };
    let boot_shared = boot_wad.as_ref().map(shared_offsets).unwrap_or_default();

    let mut donors = HashMap::new();
    let mut twin_mismatch = 0usize;
    for font in candidates {
        let hash = wad_path_hash(&font);
        let Some(slot) = ui_slots.get(&hash) else {
            continue;
        };
        if !bootstrap_twin_matches(boot_wad.as_ref(), &boot_shared, slot) {
            twin_mismatch += 1;
            continue;
        }
        donors.insert(hash, font);
    }
    if let Some((len, modified)) = stamp {
        write_disk_font_cache(&ui_path, len, modified, loc_list.clone(), &donors);
        if let Ok(mut guard) = FONT_DONOR_CACHE.get_or_init(|| Mutex::new(None)).lock() {
            *guard = Some((ui_path, len, modified, loc_list, donors.clone()));
        }
    }
    info!(
        locales = ?locales,
        donors = donors.len(),
        twin_mismatch,
        "Dynamic font donors discovered from ux/fonts"
    );
    donors
}

#[cfg(test)]
mod tests;
