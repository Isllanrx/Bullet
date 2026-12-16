mod hosted;
mod pass;
mod stage;

pub use pass::{BorrowPass, run, run_in};

use super::super::plan::ModEntry;
use super::super::stats;
use super::index::prop_file_references;
use super::place::{Redirects, file_remap, string_remap};
use bullet_wad::hash::{content_checksum, wad_path_hash};
use bullet_wad::prop::{is_prop, parse_prop_file, repoint_file_refs, serialize_prop_file};
use bullet_wad::wad::CompressionType;
use std::collections::{HashMap, HashSet};
use tracing::debug;

#[derive(Debug, Default)]
pub struct RewriteOutcome {
    pub entries: HashMap<u64, ModEntry>,
    pub covered_by: HashMap<u64, Vec<u64>>,
    pub unreachable: HashSet<u64>,
}

fn named_redirects(payload: &[u8], redirects: &Redirects) -> (Vec<u64>, Vec<u64>, Vec<u64>) {
    let mut by_link = Vec::new();
    if let Ok(file) = parse_prop_file(payload) {
        for link in &file.links {
            let hash = wad_path_hash(link);
            if redirects.contains_key(&hash) {
                by_link.push(hash);
            }
        }
    }
    let Some((files, strings)) = stats::parsed(prop_file_references(payload)) else {
        return (by_link, Vec::new(), Vec::new());
    };
    let by_file = files
        .into_iter()
        .filter(|hash| redirects.contains_key(hash))
        .collect();
    let by_string = strings
        .into_iter()
        .map(|text| wad_path_hash(&String::from_utf8_lossy(&text)))
        .filter(|hash| redirects.contains_key(hash))
        .collect();
    (by_link, by_file, by_string)
}

fn rewritten_bin(
    payload: &[u8],
    redirects: &Redirects,
    files: &std::collections::BTreeMap<u64, u64>,
    strings: &std::collections::BTreeMap<Vec<u8>, Vec<u8>>,
) -> Option<Vec<u8>> {
    let mut file = stats::parsed(parse_prop_file(payload))?;
    for link in &mut file.links {
        let hash = wad_path_hash(link);
        if let Some(new_path) = redirects.get(&hash).and_then(|t| t.path.as_deref()) {
            *link = new_path.to_owned();
        }
    }
    for object in &mut file.entries {
        if let Some(Some(body)) = stats::parsed(repoint_file_refs(&object.body, files, strings)) {
            object.body = body;
        }
    }
    serialize_prop_file(&file).ok()
}

fn as_entry(source: &ModEntry, payload: &[u8]) -> Option<ModEntry> {
    let data = payload.to_vec();
    Some(ModEntry {
        path: source.path.clone(),
        hash: source.hash,
        game_wad: source.game_wad.clone(),
        checksum: content_checksum(&data),
        data,
        compression: CompressionType::Raw,
        uncompressed_size: payload.len(),
    })
}

pub fn repoint_mod_bins(
    entries: &[ModEntry],
    redirects: &Redirects,
    original_paths: &HashMap<u64, String>,
) -> RewriteOutcome {
    let mut outcome = RewriteOutcome::default();
    if redirects.is_empty() {
        return outcome;
    }
    let files = file_remap(redirects);
    let strings = string_remap(redirects, original_paths);
    for entry in entries {
        let Some(payload) = entry.payload() else {
            continue;
        };
        if !is_prop(&payload) {
            continue;
        }
        let (by_link, by_file, by_string) = named_redirects(&payload, redirects);
        if by_link.is_empty() && by_file.is_empty() && by_string.is_empty() {
            continue;
        }
        let mut named: Vec<u64> = by_file;
        for hash in by_link {
            if redirects
                .get(&hash)
                .and_then(|t| t.path.as_deref())
                .is_some()
            {
                named.push(hash);
            } else {
                outcome.unreachable.insert(hash);
            }
        }
        for hash in by_string {
            let replaceable = original_paths
                .get(&hash)
                .is_some_and(|path| strings.contains_key(path.to_ascii_lowercase().as_bytes()));
            if replaceable {
                named.push(hash);
            } else {
                outcome.unreachable.insert(hash);
            }
        }
        let rewritten = rewritten_bin(&payload, redirects, &files, &strings)
            .and_then(|payload| as_entry(entry, &payload));
        let Some(new_entry) = rewritten else {
            outcome.unreachable.extend(named);
            continue;
        };
        for hash in named {
            outcome.covered_by.entry(hash).or_default().push(entry.hash);
        }
        outcome.entries.insert(entry.hash, new_entry);
    }
    debug!(
        bins = outcome.entries.len(),
        covered = outcome.covered_by.len(),
        unreachable = outcome.unreachable.len(),
        "Mod BINs repointed at the borrowed slots"
    );
    outcome
}

#[cfg(test)]
mod tests;
