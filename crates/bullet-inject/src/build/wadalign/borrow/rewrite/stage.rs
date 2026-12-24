use super::super::index::prop_file_references;
use super::super::place::{BorrowOutcome, host_overflow};
use super::super::pool::{BorrowSlot, CandidatePool};
use super::repoint_mod_bins;
use crate::build::wadalign::plan::ModEntry;
use crate::build::wadalign::skin0;
use crate::build::wadalign::stats;
use bullet_wad::hash::{content_checksum, wad_path_hash};
use bullet_wad::prop::{is_prop, parse_prop_file};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::AtomicBool;

pub(super) fn collect_bin_references<'a>(
    entries: impl IntoIterator<Item = &'a ModEntry>,
) -> (HashSet<u64>, HashSet<String>) {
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
    let of_champions: HashSet<u64> = entries
        .iter()
        .filter(|entry| {
            let folder = entry.game_wad.as_deref().and_then(Path::parent);
            folder.is_some_and(|folder| folder.ends_with("Champions"))
        })
        .map(|entry| entry.hash)
        .collect();
    let mut others = entries.iter().filter(|e| !of_champions.contains(&e.hash));
    others.any(|entry| {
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

pub(super) type Names = HashMap<u64, Vec<u64>>;

pub(super) fn add_names(names: &mut Names, covered_by: &HashMap<u64, Vec<u64>>) {
    for (target, bins) in covered_by {
        for bin in bins {
            names.entry(*bin).or_default().push(*target);
        }
    }
}

fn hashes_of(entries: &[ModEntry], indices: &[usize]) -> HashSet<u64> {
    indices
        .iter()
        .filter_map(|&i| entries.get(i).map(|e| e.hash))
        .collect()
}

fn hosted_whole(
    pool: &mut CandidatePool,
    entries: &[ModEntry],
    indices: &[usize],
    cancel: &AtomicBool,
) -> BorrowOutcome {
    let picked: Vec<&ModEntry> = indices.iter().filter_map(|&i| entries.get(i)).collect();
    host_overflow(pool, &picked, cancel)
}

pub(super) fn host_staged(
    pool: &mut CandidatePool,
    entries: &mut [ModEntry],
    by_priority: &[Vec<usize>],
    prop_flags: &[bool],
    paths: &HashMap<u64, String>,
    cancel: &AtomicBool,
) -> (BorrowOutcome, Names) {
    let mut hosted = BorrowOutcome::default();
    let mut names = Names::new();
    let mut targets = HashSet::new();
    for group in by_priority {
        targets.extend(hashes_of(entries, group));
        let (mut waiting, first): (Vec<usize>, Vec<usize>) = group.iter().partition(|&&i| {
            prop_flags.get(i).copied().unwrap_or(false)
                && entries.get(i).is_some_and(|e| references_any(e, &targets))
        });
        let held = reserve_bins(pool, entries, &waiting);
        hosted.extend(hosted_whole(pool, entries, &first, cancel));
        for slot in held {
            pool.release(slot);
        }
        while !waiting.is_empty() {
            let unhosted = hashes_of(entries, &waiting);
            let (parents, children): (Vec<usize>, Vec<usize>) = waiting
                .iter()
                .partition(|&&i| entries.get(i).is_some_and(|e| references_any(e, &unhosted)));
            let (ready, later) = if children.is_empty() {
                (parents, children)
            } else {
                (children, parents)
            };
            let sources: Vec<ModEntry> = ready
                .iter()
                .filter_map(|&i| entries.get(i).cloned())
                .collect();
            let rewritten = repoint_mod_bins(&sources, &hosted.redirects, paths);
            add_names(&mut names, &rewritten.covered_by);
            for &index in &ready {
                if let Some(slot) = entries.get_mut(index)
                    && let Some(updated) = rewritten.entries.get(&slot.hash)
                {
                    *slot = ModEntry {
                        game_wad: slot.game_wad.clone(),
                        ..updated.clone()
                    };
                }
            }
            hosted.extend(hosted_whole(pool, entries, &ready, cancel));
            waiting = later;
        }
    }
    (hosted, names)
}

pub(super) fn reserve_bins(
    pool: &mut CandidatePool,
    entries: &[ModEntry],
    indices: &[usize],
) -> Vec<BorrowSlot> {
    let mut seen = HashSet::new();
    let mut held = Vec::new();
    for payload in indices
        .iter()
        .filter_map(|&i| entries.get(i).and_then(ModEntry::payload))
    {
        if seen.insert((content_checksum(&payload), payload.len())) {
            held.extend(skin0::reserve(pool, &payload));
        }
    }
    held
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::wadalign::borrow::UNLOADED_DONOR_PATHS;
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
        let (outcome, names) = host_staged(
            &mut pool,
            &mut entries,
            &[vec![0, 1]],
            &[true, true],
            &HashMap::new(),
            &AtomicBool::new(false),
        );
        assert_eq!(
            names.get(&wad_path_hash(skin)),
            Some(&vec![wad_path_hash(anim)])
        );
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

    #[test]
    fn a_file_a_champion_archive_holds_is_not_a_tft_file() {
        let glow = "assets/shared/particles/tft/tft11_kayn_base_e_trail.tex";
        let own = "assets/characters/ahri/skins/base/particles/tft_ahri_base_swirl.tex";
        let held_by = |archive: &str, path: &str| ModEntry {
            game_wad: Some(PathBuf::from(archive)),
            ..make_bin(path, Vec::new())
        };
        let champion = |path| held_by("Champions/Ahri.wad.client", path);
        let global = |path| held_by("Global.wad.client", path);

        assert!(!entries_touch_tft(&[champion(own)]));
        assert!(!entries_touch_tft(&[global(glow), champion(glow)]));
        assert!(entries_touch_tft(&[global(glow)]));
        assert!(entries_touch_tft(&[
            champion(own),
            held_by(
                "TFTSet13.wad.client",
                "assets/characters/tft13_ahri/body.tex"
            )
        ]));
    }
}
