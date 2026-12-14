use super::super::banks::discover_bank_donors;
use super::super::index::prop_file_references;
use super::super::place::{Redirects, host_overflow, links_borrowed_files, warn_unplaced};
use super::super::pool::{CandidatePool, unloaded_donors, unloaded_donors_for};
use super::hosted::BinHoster;
use super::repoint_mod_bins;
use crate::build::wadalign::host_index::HostIndex;
use crate::build::wadalign::plan::{self, ModEntry, PlanOutcome};
use crate::build::wadalign::skin0;
use crate::error::InjectError;
use bullet_wad::hash::wad_path_hash;
use bullet_wad::prop::{is_prop, parse_prop_file};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use tracing::{error, warn};

#[derive(Debug, Default)]
pub struct BorrowPass {
    pub plan: PlanOutcome,
    pub borrowed: Vec<plan::Placement>,
    pub redirects: Redirects,
    pub dropped: usize,
    pub rewritten: usize,
    pub skin0_slots: usize,
    pub abandoned: bool,
}

fn collect_bin_references(entries: &[ModEntry]) -> (HashSet<u64>, HashSet<String>) {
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
        if let Ok((files, strings)) = prop_file_references(&payload) {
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

fn entries_touch_tft(entries: &[ModEntry]) -> bool {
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

fn build_pool(
    game_dir: Option<&Path>,
    hosts: &HostIndex,
    paths: &HashMap<u64, String>,
    referenced_lower: &HashSet<String>,
    replaced: &HashSet<u64>,
    used: &HashSet<(PathBuf, u64)>,
    tft_mod: bool,
) -> CandidatePool {
    let mut donors = match game_dir {
        Some(dir) => unloaded_donors_for(dir, hosts),
        None => unloaded_donors(),
    };
    if tft_mod {
        donors.retain(|_, path| {
            let lower = path.to_ascii_lowercase();
            !lower.starts_with("assets/maps/particles/tft/")
                && !lower.starts_with("assets/loot/companions/")
        });
    }
    let banks = discover_bank_donors(hosts, referenced_lower, replaced, used);
    let mut pool = CandidatePool::from_index(hosts, paths, &donors).with_banks(banks);
    pool.exclude_hashes(replaced);
    pool.exclude_slots(used);
    if game_dir.is_some() {
        pool.enable_lazy_patch_guard();
    }
    pool
}

fn has_own_slot(hosts: &HostIndex, hash: u64) -> bool {
    hosts
        .values()
        .flatten()
        .any(|slot| slot.path_hash == hash && !slot.shared)
}

pub fn run(
    hosts: &HostIndex,
    entries: &mut [ModEntry],
    first: PlanOutcome,
) -> Result<BorrowPass, InjectError> {
    run_in(None, hosts, entries, first)
}

pub fn run_in(
    game_dir: Option<&Path>,
    hosts: &HostIndex,
    entries: &mut [ModEntry],
    first: PlanOutcome,
) -> Result<BorrowPass, InjectError> {
    let mut state = first;
    let replaced: HashSet<u64> = entries.iter().map(|e| e.hash).collect();
    let paths: HashMap<u64, String> = entries
        .iter()
        .filter(|e| !e.path.is_empty())
        .map(|e| (e.hash, e.path.clone()))
        .collect();
    let (referenced_hashes, referenced_lower) = collect_bin_references(entries);
    let prop_flags: Vec<bool> = entries
        .iter()
        .map(|e| e.payload().is_some_and(|p| is_prop(&p)))
        .collect();
    let skin0_index = entries
        .iter()
        .position(|e| skin0::skin0_path_of(e).is_some());

    let mut borrowable_indices = Vec::new();
    let mut deferred_bin_indices = Vec::new();
    let mut unreferenced_new: HashSet<u64> = HashSet::new();
    for &index in &state.overflow {
        if Some(index) == skin0_index {
            continue;
        }
        let Some(entry) = entries.get(index) else {
            continue;
        };
        let referenced_by_mod = referenced_hashes.contains(&entry.hash);
        let own = has_own_slot(hosts, entry.hash);
        if !prop_flags[index] {
            if own || referenced_by_mod {
                borrowable_indices.push(index);
            } else {
                unreferenced_new.insert(entry.hash);
            }
            continue;
        }
        if referenced_by_mod {
            borrowable_indices.push(index);
        } else if own {
            deferred_bin_indices.push(index);
        } else {
            unreferenced_new.insert(entry.hash);
        }
    }
    state
        .placed_entries
        .extend(unreferenced_new.iter().copied());

    let mut pool = build_pool(
        game_dir,
        hosts,
        &paths,
        &referenced_lower,
        &replaced,
        &state.used,
        entries_touch_tft(entries),
    );

    let mut picked: Vec<&ModEntry> = borrowable_indices
        .iter()
        .filter_map(|i| entries.get(*i))
        .collect();
    picked.sort_by_key(|e| std::cmp::Reverse(e.uncompressed_size));
    let mut hosted = host_overflow(&mut pool, &picked);

    for &index in &borrowable_indices {
        if prop_flags[index]
            && let Some(entry) = entries.get(index)
            && !hosted.redirects.contains_key(&entry.hash)
            && has_own_slot(hosts, entry.hash)
        {
            deferred_bin_indices.push(index);
        }
    }

    let mut rewrite = repoint_mod_bins(entries, &hosted.redirects, &paths);
    let rewritten_count = rewrite.entries.len();
    let mut rewritten_indices = Vec::new();
    for (index, entry) in entries.iter_mut().enumerate() {
        if !unreferenced_new.contains(&entry.hash)
            && let Some(new_entry) = rewrite.entries.remove(&entry.hash)
        {
            *entry = new_entry;
            rewritten_indices.push(index);
        }
    }

    if !rewritten_indices.is_empty() {
        let rewritten_hashes: HashSet<u64> = rewritten_indices
            .iter()
            .filter_map(|&i| entries.get(i).map(|e| e.hash))
            .collect();
        let own_keys_to_drop: HashSet<(PathBuf, u64)> = hosts
            .values()
            .flatten()
            .filter(|s| rewritten_hashes.contains(&s.path_hash))
            .map(|s| (s.wad_path.clone(), s.data_offset))
            .collect();
        state
            .placements
            .retain(|p| !own_keys_to_drop.contains(&(p.wad_path.clone(), p.data_offset)));
        state.used.retain(|k| !own_keys_to_drop.contains(k));
        state
            .placed_entries
            .retain(|h| !rewritten_hashes.contains(h));
    }

    let empty_shared = HashSet::new();
    let mut written_shared = HashSet::new();
    let mut skin0_slots = 0usize;
    let mut bin_parts = Vec::new();
    if let Some(s0_idx) = skin0_index {
        let s0_hash = entries[s0_idx].hash;
        if !state.placed_entries.contains(&s0_hash) && has_own_slot(hosts, s0_hash) {
            if let Some(placed) = plan::place_own_slot(
                hosts,
                &entries[s0_idx],
                s0_idx,
                &mut state.used,
                &empty_shared,
                &mut written_shared,
            ) {
                state.placements.extend(placed);
                state.placed_entries.insert(s0_hash);
            } else {
                match skin0::apply_with_pool(hosts, entries, &mut pool)? {
                    Some(placed_s0) => {
                        skin0_slots = placed_s0.global_slots;
                        for p in &placed_s0.placements {
                            state.used.insert((p.wad_path.clone(), p.data_offset));
                        }
                        state.placements.extend(placed_s0.placements);
                        state.placed_entries.insert(placed_s0.skin0_hash);
                    }
                    None if !hosted.redirects.is_empty() => {
                        error!(
                            borrowed = hosted.redirects.len(),
                            "The skin0 stub found no host slot, so the borrowed assets would have nothing pointing at them; the patch is abandoned"
                        );
                        return Ok(BorrowPass {
                            abandoned: true,
                            ..BorrowPass::default()
                        });
                    }
                    None => {}
                }
            }
        }
    }

    let mut bins_to_place: Vec<usize> = deferred_bin_indices;
    for idx in rewritten_indices {
        if Some(idx) != skin0_index && !bins_to_place.contains(&idx) {
            bins_to_place.push(idx);
        }
    }

    let mut hoster = BinHoster::new(hosts);
    for idx in bins_to_place {
        let Some(entry) = entries.get(idx) else {
            continue;
        };
        if state.placed_entries.contains(&entry.hash) || hosted.redirects.contains_key(&entry.hash)
        {
            continue;
        }
        if let Some(placed) = plan::place_own_slot(
            hosts,
            entry,
            idx,
            &mut state.used,
            &empty_shared,
            &mut written_shared,
        ) {
            state.placements.extend(placed);
            state.placed_entries.insert(entry.hash);
            continue;
        }
        let linkable = entry.game_wad.as_deref().is_some_and(links_borrowed_files);
        if linkable && let Some(bin) = hoster.host(&mut pool, entry, &state.used) {
            for key in bin.own_keys {
                state.used.insert(key);
            }
            for part in &bin.parts {
                state.used.insert((part.wad_path.clone(), part.data_offset));
            }
            state.placements.extend(bin.own);
            bin_parts.extend(bin.parts);
            state.placed_entries.insert(entry.hash);
        }
    }

    let mut dropped = Vec::new();
    for hash in hosted.redirects.keys().copied().collect::<Vec<_>>() {
        let reachable =
            !rewrite.unreachable.contains(&hash) && rewrite.covered_by.contains_key(&hash);
        if !reachable {
            dropped.push(hash);
        }
    }
    dropped.sort_unstable();
    let dropped_hashes: HashSet<u64> = dropped.iter().copied().collect();
    let kept_targets: HashSet<u64> = hosted
        .redirects
        .iter()
        .filter(|(h, _)| !dropped_hashes.contains(h))
        .map(|(_, t)| t.path_hash)
        .collect();
    let mut keep: Vec<plan::Placement> = hosted
        .placements
        .into_iter()
        .filter(|(hash, _)| {
            !dropped_hashes.contains(hash)
                || hosted
                    .redirects
                    .get(hash)
                    .is_some_and(|t| kept_targets.contains(&t.path_hash))
        })
        .map(|(hash, placement)| {
            state.placed_entries.insert(hash);
            state
                .used
                .insert((placement.wad_path.clone(), placement.data_offset));
            placement
        })
        .collect();
    keep.extend(bin_parts);
    for hash in &dropped {
        hosted.redirects.remove(hash);
    }
    state
        .placed_entries
        .extend(hosted.redirects.keys().copied());
    for &idx in &state.overflow {
        if let Some(entry) = entries.get(idx)
            && !state.placed_entries.contains(&entry.hash)
            && let Some(placed) =
                plan::place_own_slot_downscaled(hosts, entry, idx, &mut state.used)
        {
            state.placements.extend(placed);
            state.placed_entries.insert(entry.hash);
        }
    }
    state.overflow.retain(|i| {
        entries
            .get(*i)
            .is_none_or(|e| !state.placed_entries.contains(&e.hash))
    });

    warn_unplaced(&hosted.skipped);
    if let Some(first_dropped) = dropped.first() {
        warn!(
            redirects = dropped.len(),
            first = format!("{first_dropped:016x}"),
            "Borrowed slots dropped: no placed BIN points at them, so the patch would be half applied"
        );
    }

    Ok(BorrowPass {
        plan: state,
        borrowed: keep,
        redirects: hosted.redirects,
        dropped: dropped.len(),
        rewritten: rewritten_count,
        skin0_slots,
        abandoned: false,
    })
}
