use super::super::index::prop_file_references;
use super::super::place::{BorrowOutcome, host_overflow};
use super::super::pool::CandidatePool;
use super::repoint_mod_bins;
use crate::build::wadalign::plan::ModEntry;
use crate::build::wadalign::stats;
use bullet_wad::hash::wad_path_hash;
use bullet_wad::prop::{is_prop, parse_prop_file};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::AtomicBool;

pub(super) fn collect_bin_references(entries: &[ModEntry]) -> (HashSet<u64>, HashSet<String>) {
    let mut hashes = HashSet::new();
    let mut strings_lower = HashSet::new();
    for entry in entries {
        let Some(payload) = entry.payload() else {
            continue;
        };
        if !is_prop(&payload) {
            continue;
        }
        if let Ok(file) = parse_prop_file(&payload) {
            for link in &file.links {
                let lower = link.to_ascii_lowercase();
                hashes.insert(wad_path_hash(&lower));
                strings_lower.insert(lower);
            }
        }
        if let Some((files, strings)) = stats::parsed(prop_file_references(&payload)) {
            hashes.extend(files);
            for raw in strings {
                let lower = String::from_utf8_lossy(&raw).to_ascii_lowercase();
                hashes.insert(wad_path_hash(&lower));
                strings_lower.insert(lower);
            }
        }
    }
    (hashes, strings_lower)
}

pub(super) fn entries_touch_tft(entries: &[ModEntry]) -> bool {
    entries.iter().any(|entry| {
        let lower_path = entry.path.to_ascii_lowercase();
        if lower_path.contains("/pettft")
            || lower_path.contains("/tft")
            || lower_path.contains("map22")
        {
            return true;
        }
        entry
            .game_wad
            .as_deref()
            .and_then(|w| w.file_name())
            .and_then(|n| n.to_str())
            .is_some_and(|name| {
                let lower = name.to_ascii_lowercase();
                lower.starts_with("companions.")
                    || lower.starts_with("tft")
                    || lower.starts_with("map22.")
                    || lower.starts_with("map21.")
            })
    })
}

fn references_any(entry: &ModEntry, targets: &HashSet<u64>) -> bool {
    let Some(payload) = entry.payload() else {
        return false;
    };
    if !is_prop(&payload) {
        return false;
    }
    if let Ok(file) = parse_prop_file(&payload)
        && file.links.iter().any(|link| {
            let h = wad_path_hash(link);
            h != entry.hash && targets.contains(&h)
        })
    {
        return true;
    }
    if let Ok((files, strings)) = prop_file_references(&payload) {
        if files
            .iter()
            .any(|&h| h != entry.hash && targets.contains(&h))
        {
            return true;
        }
        if strings.iter().any(|raw| {
            let h = wad_path_hash(&String::from_utf8_lossy(raw));
            h != entry.hash && targets.contains(&h)
        }) {
            return true;
        }
    }
    false
}

pub(super) fn host_staged(
    pool: &mut CandidatePool,
    entries: &mut [ModEntry],
    borrowable: &[usize],
    prop_flags: &[bool],
    paths: &HashMap<u64, String>,
    cancel: &AtomicBool,
) -> (BorrowOutcome, HashSet<u64>) {
    let borrow_hashes: HashSet<u64> = borrowable
        .iter()
        .filter_map(|&i| entries.get(i).map(|e| e.hash))
        .collect();

    let mut stage1 = Vec::new();
    let mut stage2 = Vec::new();
    for &idx in borrowable {
        if prop_flags.get(idx).copied().unwrap_or(false)
            && entries
                .get(idx)
                .is_some_and(|e| references_any(e, &borrow_hashes))
        {
            stage2.push(idx);
        } else {
            stage1.push(idx);
        }
    }

    let mut picked1: Vec<&ModEntry> = stage1.iter().filter_map(|&i| entries.get(i)).collect();
    picked1.sort_by_key(|e| std::cmp::Reverse(e.uncompressed_size));
    let mut hosted = host_overflow(pool, &picked1, cancel);
    let mut pre_covered = HashSet::new();

    if stage2.is_empty() {
        return (hosted, pre_covered);
    }

    let mut stage2_covered: HashMap<u64, Vec<u64>> = HashMap::new();
    if !hosted.redirects.is_empty() {
        let mut stage2_entries: Vec<ModEntry> = stage2
            .iter()
            .filter_map(|&i| entries.get(i).cloned())
            .collect();
        let mut rewritten = repoint_mod_bins(&stage2_entries, &hosted.redirects, paths);
        stage2_covered = rewritten.covered_by;
        for (&idx, item) in stage2.iter().zip(stage2_entries.iter_mut()) {
            if let Some(updated) = rewritten.entries.remove(&item.hash)
                && let Some(slot) = entries.get_mut(idx)
            {
                *slot = updated;
            }
        }
    }

    let mut picked2: Vec<&ModEntry> = stage2.iter().filter_map(|&i| entries.get(i)).collect();
    picked2.sort_by_key(|e| std::cmp::Reverse(e.uncompressed_size));
    let second = host_overflow(pool, &picked2, cancel);
    for (target_hash, parents) in stage2_covered {
        if parents.iter().any(|p| second.redirects.contains_key(p)) {
            pre_covered.insert(target_hash);
        }
    }
    hosted.placements.extend(second.placements);
    hosted.redirects.extend(second.redirects);
    hosted.skipped.extend(second.skipped);
    (hosted, pre_covered)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::wadalign::borrow::pool::UNLOADED_DONOR_PATHS;
    use crate::build::wadalign::host_index::{HostIndex, HostSlot};
    use bullet_wad::CompressionType;
    use bullet_wad::align::SlotSpec;
    use bullet_wad::prop::{PropFile, parse_prop_file, serialize_prop_file};
    use std::path::PathBuf;

    fn make_bin(path: &str, links: Vec<String>) -> ModEntry {
        let payload = serialize_prop_file(&PropFile {
            version: 3,
            links,
            entries: Vec::new(),
        })
        .expect("serialize");
        ModEntry {
            path: path.to_owned(),
            hash: wad_path_hash(path),
            game_wad: Some(PathBuf::from("Champions/Viego.wad.client")),
            data: zstd::bulk::compress(&payload, 3).expect("zstd"),
            compression: CompressionType::Zstd,
            uncompressed_size: payload.len(),
            checksum: 0,
        }
    }

    #[test]
    fn host_staged_rewrites_parent_bin_before_hosting_it_into_a_borrowed_slot() {
        let anim = "data/characters/viego/animations/skin43.bin";
        let skin = "data/characters/viego/skins/skin43.bin";
        let mut entries = vec![
            make_bin(anim, Vec::new()),
            make_bin(skin, vec![anim.to_owned()]),
        ];
        let mut hosts = HostIndex::new();
        hosts.insert(
            "global".into(),
            (0..2)
                .map(|i| HostSlot {
                    wad_path: PathBuf::from("Global.wad.client"),
                    path_hash: wad_path_hash(UNLOADED_DONOR_PATHS[i]),
                    data_offset: (i as u64 + 1) * 4096,
                    spec: SlotSpec {
                        csz: 2048,
                        usz: 4096,
                        checksum: 0xABCD_0000 + i as u64,
                        kind: CompressionType::Zstd,
                    },
                    shared: false,
                })
                .collect(),
        );
        let donors: HashMap<u64, String> = UNLOADED_DONOR_PATHS[..2]
            .iter()
            .map(|p| (wad_path_hash(p), (*p).to_owned()))
            .collect();
        let mut pool = CandidatePool::from_index(&hosts, &HashMap::new(), &donors);
        let (outcome, pre_covered) = host_staged(
            &mut pool,
            &mut entries,
            &[0, 1],
            &[true, true],
            &HashMap::new(),
            &AtomicBool::new(false),
        );
        assert!(pre_covered.contains(&wad_path_hash(anim)));
        let anim_donor = outcome.redirects[&wad_path_hash(anim)]
            .path
            .as_deref()
            .expect("anim donor");
        let skin_chunk = outcome
            .placements
            .iter()
            .find(|(h, _)| *h == wad_path_hash(skin))
            .map(|(_, p)| zstd::stream::decode_all(p.chunk.as_slice()).expect("decode"))
            .expect("hosted skin43");
        let parsed = parse_prop_file(&skin_chunk).expect("parse hosted skin43");
        assert_eq!(parsed.links, vec![anim_donor.to_owned()]);
    }
}
