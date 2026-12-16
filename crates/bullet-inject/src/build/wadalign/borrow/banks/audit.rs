use super::super::super::host_index::{HostIndex, is_map_wad_path};
use super::super::super::plan::{ModEntry, Placement};
use super::super::super::stats::entry_name;
use super::super::place::Redirects;
use bullet_wad::CompressionType;
use bullet_wad::align::{bank_stem, is_bnk, wwise_hash};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::Read;
use std::path::Path;
use tracing::warn;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct BankAudit {
    pub off_map: Vec<String>,
    pub shared_ids: Vec<String>,
}

fn head(entry: &ModEntry) -> Option<[u8; 16]> {
    let mut out = [0u8; 16];
    match entry.compression {
        CompressionType::Raw => out.copy_from_slice(entry.data.get(..16)?),
        CompressionType::Zstd | CompressionType::ZstdChunked => {
            zstd::stream::read::Decoder::new(&entry.data[..])
                .ok()?
                .read_exact(&mut out)
                .ok()?;
        }
        _ => return None,
    }
    Some(out)
}

fn bank_id(entry: &ModEntry) -> Option<u32> {
    let head = head(entry)?;
    is_bnk(&head).then(|| u32::from_le_bytes([head[12], head[13], head[14], head[15]]))
}

fn wad_name(path: &Path) -> &str {
    path.file_name().and_then(|n| n.to_str()).unwrap_or("?")
}

fn mounted(wad: &Path, expected: Option<&str>) -> bool {
    if !is_map_wad_path(wad) {
        return true;
    }
    expected.is_some_and(|mount| bullet_wad::hash::mount_name(wad_name(wad)) == mount)
}

#[must_use]
pub fn audit(
    hosts: &HostIndex,
    entries: &[ModEntry],
    placed: &HashSet<u64>,
    redirects: &Redirects,
    placements: &[Placement],
    map_id: Option<u32>,
) -> BankAudit {
    let written: HashSet<(&Path, u64)> = placements
        .iter()
        .map(|p| (p.wad_path.as_path(), p.data_offset))
        .collect();
    let mut homes: HashMap<u64, Vec<&Path>> = HashMap::new();
    for slot in hosts.values().flatten() {
        if written.contains(&(slot.wad_path.as_path(), slot.data_offset)) {
            homes
                .entry(slot.path_hash)
                .or_default()
                .push(slot.wad_path.as_path());
        }
    }
    let expected = map_id.map(|id| format!("map{id}"));
    let mut by_id: BTreeMap<u32, BTreeSet<String>> = BTreeMap::new();
    let mut out = BankAudit::default();
    for entry in entries.iter().filter(|e| placed.contains(&e.hash)) {
        let Some(own_id) = bank_id(entry) else {
            continue;
        };
        let (id, name, slot_hash) = match redirects.get(&entry.hash) {
            Some(target) => (
                target
                    .path
                    .as_deref()
                    .map_or(own_id, |p| wwise_hash(bank_stem(p))),
                target
                    .path
                    .clone()
                    .unwrap_or_else(|| format!("{:016x}", target.path_hash)),
                target.path_hash,
            ),
            None => (own_id, entry_name(entry), entry.hash),
        };
        if let Some(wads) = homes.get(&slot_hash)
            && !wads.iter().any(|w| mounted(w, expected.as_deref()))
        {
            let names: BTreeSet<&str> = wads.iter().map(|w| wad_name(w)).collect();
            out.off_map.push(format!(
                "{} -> {name} in {} (bank id {id:#010x})",
                entry_name(entry),
                names.into_iter().collect::<Vec<_>>().join("+")
            ));
        }
        by_id.entry(id).or_default().insert(name);
    }
    for (id, names) in by_id.into_iter().filter(|(_, n)| n.len() > 1) {
        out.shared_ids.push(format!(
            "{id:#010x}: {}",
            names.into_iter().collect::<Vec<_>>().join(", ")
        ));
    }
    out
}

pub fn warn_risks(
    hosts: &HostIndex,
    entries: &[ModEntry],
    placed: &HashSet<u64>,
    redirects: &Redirects,
    placements: &[Placement],
    map_id: Option<u32>,
) -> BankAudit {
    let found = audit(hosts, entries, placed, redirects, placements, map_id);
    let map = map_id.map_or_else(|| "unknown".to_owned(), |id| id.to_string());
    if !found.off_map.is_empty() {
        warn!(
            count = found.off_map.len(),
            map = %map,
            banks = ?found.off_map,
            "Sound banks written only into map WADs this match does not mount; the game cannot load them, so those sounds stay silent or play the base game"
        );
    }
    if !found.shared_ids.is_empty() {
        warn!(
            count = found.shared_ids.len(),
            map = %map,
            banks = ?found.shared_ids,
            "Sound banks loaded together share a Wwise bank ID; Wwise keeps the first one loaded, so the sounds of the others are missing"
        );
    }
    found
}

#[cfg(test)]
#[path = "audit_tests.rs"]
mod tests;
