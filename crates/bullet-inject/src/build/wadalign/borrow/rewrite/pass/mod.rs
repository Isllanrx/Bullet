mod demand;

use super::super::assign::Refusal;
use super::super::banks::discover_bank_donors_for_map;
use super::super::donors::{
    LOOT_TIER, STATIC_TIER, loot_donors, skips_unloaded_donors, unloaded_donors,
    unloaded_donors_for,
};
use super::super::freed::reachable;
use super::super::place::{Redirects, is_texture, links_borrowed_files};
use super::super::pool::{BorrowSlot, CandidatePool};
use super::hosted::BinHoster;
use super::repoint_mod_bins;
use super::stage::{Names, add_names, entries_touch_tft, host_staged, reserve_bins};
use crate::build::wadalign::host_index::HostIndex;
use crate::build::wadalign::plan::{self, ModEntry, Placement, PlanOutcome};
use crate::build::wadalign::skin0;
use crate::build::wadalign::stats::{self, Clock, Step, entry_name};
use crate::error::InjectError;
use demand::Demand;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use tracing::warn;

#[derive(Debug, Default)]
pub struct BorrowPass {
    pub plan: PlanOutcome,
    pub borrowed: Vec<Placement>,
    pub redirects: Redirects,
    pub dropped: Vec<u64>,
    pub unreferenced: HashSet<u64>,
    pub refused: HashMap<u64, Refusal>,
    pub lowered: usize,
    pub rewritten: usize,
    pub skin0_slots: usize,
    pub base_look: bool,
}

fn build_pool(
    game_dir: Option<&Path>,
    hosts: &HostIndex,
    entries: &[ModEntry],
    paths: &HashMap<u64, String>,
    demand: &Demand,
    state: &PlanOutcome,
) -> CandidatePool {
    let map_id = crate::build::wadalign::active_map_id();
    let touches_tft = entries_touch_tft(entries);
    let mut donors = match game_dir {
        Some(dir) => unloaded_donors_for(dir, hosts),
        None => unloaded_donors(),
    };
    if touches_tft {
        donors.retain(|_, path| {
            let lower = path.to_ascii_lowercase();
            !lower.starts_with("assets/maps/particles/tft/")
                && !lower.starts_with("assets/loot/companions/")
        });
    }
    let replaced: HashSet<u64> = entries.iter().map(|e| e.hash).collect();
    let banks =
        discover_bank_donors_for_map(hosts, map_id, &demand.named_lower, &replaced, &state.used);
    let written = state.placements.iter().map(|p| p.wad_path.clone());
    let own_bins = entries
        .iter()
        .zip(&demand.is_bin)
        .filter(|(_, is_bin)| **is_bin)
        .filter_map(|(entry, _)| entry.game_wad.clone());
    let mut pool = CandidatePool::from_index(hosts, paths, &donors)
        .with_banks(banks, written.chain(own_bins).collect());
    if game_dir.is_some() && !touches_tft && !skips_unloaded_donors(map_id) {
        pool = pool.with_loot(hosts, &loot_donors(hosts), &demand.named);
    }
    pool.exclude_hashes(&replaced);
    pool.exclude_slots(&state.used);
    if game_dir.is_some() {
        pool.enable_lazy_patch_guard();
    }
    pool
}

fn release_all(pool: &mut CandidatePool, held: Vec<BorrowSlot>) {
    for slot in held {
        pool.release(slot);
    }
}

fn apply_rewritten(
    hosts: &HostIndex,
    entries: &mut [ModEntry],
    mut rewritten: HashMap<u64, ModEntry>,
    state: &mut PlanOutcome,
) -> Vec<usize> {
    let mut changed = Vec::new();
    for (index, entry) in entries.iter_mut().enumerate() {
        if let Some(new_entry) = rewritten.remove(&entry.hash) {
            *entry = new_entry;
            changed.push(index);
        }
    }
    if changed.is_empty() {
        return changed;
    }
    let hashes: HashSet<u64> = changed.iter().map(|&i| entries[i].hash).collect();
    let stale: HashSet<(PathBuf, u64)> = hosts
        .values()
        .flatten()
        .filter(|slot| hashes.contains(&slot.path_hash))
        .map(|slot| slot.key())
        .collect();
    state
        .placements
        .retain(|p| !stale.contains(&(p.wad_path.clone(), p.data_offset)));
    state.used.retain(|key| !stale.contains(key));
    state.placed_entries.retain(|hash| !hashes.contains(hash));
    changed
}

fn place_whole(
    hosts: &HostIndex,
    entries: &[ModEntry],
    index: usize,
    state: &mut PlanOutcome,
) -> bool {
    let entry = &entries[index];
    let Some(placed) = plan::place_own_slot(hosts, entry, index, &mut state.used, false) else {
        return false;
    };
    state.placements.extend(placed);
    state.placed_entries.insert(entry.hash);
    true
}

fn place_skin0(
    hosts: &HostIndex,
    entries: &[ModEntry],
    index: usize,
    pool: &mut CandidatePool,
    state: &mut PlanOutcome,
) -> Result<usize, InjectError> {
    if place_whole(hosts, entries, index, state) {
        return Ok(0);
    }
    let Some(placed) = skin0::apply_with_pool(hosts, entries, pool)? else {
        return Ok(0);
    };
    for p in &placed.placements {
        state.used.insert((p.wad_path.clone(), p.data_offset));
    }
    state.placements.extend(placed.placements);
    state.placed_entries.insert(placed.skin0_hash);
    Ok(placed.global_slots)
}

pub fn run(
    hosts: &HostIndex,
    entries: &mut [ModEntry],
    first: PlanOutcome,
) -> Result<BorrowPass, InjectError> {
    run_in(None, hosts, entries, first, &AtomicBool::new(false))
}

pub fn run_in(
    game_dir: Option<&Path>,
    hosts: &HostIndex,
    entries: &mut [ModEntry],
    first: PlanOutcome,
    cancel: &AtomicBool,
) -> Result<BorrowPass, InjectError> {
    let checked = || {
        if cancel.load(Ordering::Relaxed) {
            Err(InjectError::Cancelled)
        } else {
            Ok(())
        }
    };
    let mut clock = Clock::start();
    let mut state = first;
    let paths: HashMap<u64, String> = entries
        .iter()
        .filter(|e| !e.path.is_empty())
        .map(|e| (e.hash, e.path.clone()))
        .collect();
    let demand = Demand::of(hosts, entries, &state.overflow);
    clock.lap(Step::Refs);

    let mut pool = build_pool(game_dir, hosts, entries, &paths, &demand, &state);
    stats::record(|s| {
        s.donors = pool.len() as u64;
        s.loot_donors = pool.left(LOOT_TIER) as u64;
        s.banks = pool.bank_len() as u64;
        s.unreferenced = demand.unreferenced.len() as u64;
    });
    clock.lap(Step::Pool);
    checked()?;

    let skin0 = demand.skin0.filter(|&i| {
        !demand.unreferenced.contains(&entries[i].hash) && demand.has_own_slot(entries[i].hash)
    });
    let skin0_overflow: Vec<usize> = skin0
        .filter(|i| state.overflow.contains(i))
        .into_iter()
        .collect();
    let held_for_skin0 = reserve_bins(&mut pool, entries, &skin0_overflow);
    let reserved: Vec<usize> = demand
        .deferred_bins
        .iter()
        .copied()
        .filter(|index| !demand.other_skins.contains(index))
        .collect();
    let held_for_bins = reserve_bins(&mut pool, entries, &reserved);
    let (mut hosted, mut names) = host_staged(
        &mut pool,
        entries,
        &demand.borrowable,
        &demand.is_bin,
        &paths,
        cancel,
    );
    stats::record(|s| {
        s.borrowed = hosted.placements.len() as u64;
        s.skipped = hosted.skipped.len() as u64;
    });
    clock.lap(Step::Borrow);
    checked()?;

    let mut rewrite = repoint_mod_bins(entries, &hosted.redirects, &paths);
    let rewritten = rewrite.entries.len();
    let mut late_names = Names::new();
    add_names(&mut late_names, &rewrite.covered_by);
    late_names.retain(|bin, _| !hosted.redirects.contains_key(bin));
    for (bin, targets) in late_names {
        names.entry(bin).or_default().extend(targets);
    }
    rewrite
        .entries
        .retain(|hash, _| !demand.unreferenced.contains(hash));
    let changed = apply_rewritten(hosts, entries, rewrite.entries, &mut state);
    stats::record(|s| s.rewritten = rewritten as u64);
    clock.lap(Step::Rewrite);

    release_all(&mut pool, held_for_skin0);
    let waiting = skin0.filter(|&i| !state.placed_entries.contains(&entries[i].hash));
    let first_try = waiting.map(|i| (i, place_skin0(hosts, entries, i, &mut pool, &mut state)));
    release_all(&mut pool, held_for_bins);
    let skin0_slots = match first_try {
        Some((index, Err(_))) => place_skin0(hosts, entries, index, &mut pool, &mut state)
            .unwrap_or_else(|e| {
                warn!(
                    skin0 = %entry_name(&entries[index]),
                    bytes = entries[index].uncompressed_size,
                    error = %e,
                    "The main skin BIN could not be placed"
                );
                0
            }),
        Some((_, Ok(slots))) => slots,
        None => 0,
    };
    clock.lap(Step::Skin0);

    let mut bins_to_place = demand.deferred_bins.clone();
    let unhosted = demand.borrowable.iter().flatten().copied().filter(|&i| {
        demand.is_bin[i]
            && !hosted.redirects.contains_key(&entries[i].hash)
            && demand.has_own_slot(entries[i].hash)
    });
    bins_to_place.extend(unhosted);
    for index in changed {
        if Some(index) != demand.skin0 && !bins_to_place.contains(&index) {
            bins_to_place.push(index);
        }
    }
    bins_to_place.sort_by_key(|index| demand.other_skins.contains(index));
    let mut hoster = BinHoster::new(hosts, cancel);
    let mut bin_parts = Vec::new();
    for index in bins_to_place {
        checked()?;
        let entry = &entries[index];
        if state.placed_entries.contains(&entry.hash)
            || hosted.redirects.contains_key(&entry.hash)
            || place_whole(hosts, entries, index, &mut state)
        {
            continue;
        }
        let linkable = entry.game_wad.as_deref().is_some_and(links_borrowed_files);
        if linkable && let Some(bin) = hoster.host(&mut pool, entry, &state.used) {
            state.used.extend(bin.own_keys);
            state.placements.extend(bin.own);
            bin_parts.extend(bin.parts);
            state.placed_entries.insert(entry.hash);
        }
    }
    clock.lap(Step::Bins);

    let starts = demand.starting_bins(entries, |hash| {
        state.placed_entries.contains(&hash) && !hosted.redirects.contains_key(&hash)
    });
    let loaded = reachable(&names, &starts);
    let mut dropped: Vec<u64> = hosted
        .redirects
        .keys()
        .copied()
        .filter(|hash| !loaded.contains(hash))
        .collect();
    dropped.sort_unstable();
    let kept_targets: HashSet<u64> = hosted
        .redirects
        .iter()
        .filter(|(hash, _)| loaded.contains(hash))
        .map(|(_, target)| target.path_hash)
        .collect();
    let mut borrowed: Vec<Placement> = hosted
        .placements
        .into_iter()
        .filter(|(hash, _)| {
            hosted
                .redirects
                .get(hash)
                .is_some_and(|target| kept_targets.contains(&target.path_hash))
        })
        .map(|(_, placement)| placement)
        .collect();
    hosted.redirects.retain(|hash, _| loaded.contains(hash));
    borrowed.extend(bin_parts);
    state
        .used
        .extend(borrowed.iter().map(|p| (p.wad_path.clone(), p.data_offset)));
    state
        .placed_entries
        .extend(hosted.redirects.keys().copied());

    for index in state.overflow.clone() {
        checked()?;
        if let Some(entry) = entries.get(index)
            && !state.placed_entries.contains(&entry.hash)
            && demand.has_own_slot(entry.hash)
            && entry.payload().is_some_and(|p| is_texture(&p))
            && let Some(placed) = plan::place_own_slot(hosts, entry, index, &mut state.used, true)
        {
            state.placements.extend(placed);
            state.placed_entries.insert(entry.hash);
        }
    }
    state.overflow.retain(|i| {
        entries.get(*i).is_none_or(|e| {
            !state.placed_entries.contains(&e.hash) && !demand.unreferenced.contains(&e.hash)
        })
    });
    stats::record(|s| {
        s.static_left = pool.left(STATIC_TIER) as u64;
        s.loot_left = pool.left(LOOT_TIER) as u64;
    });
    clock.lap(Step::Downscale);
    checked()?;

    Ok(BorrowPass {
        plan: state,
        borrowed,
        redirects: hosted.redirects,
        dropped,
        unreferenced: demand.unreferenced,
        refused: hosted.refused,
        lowered: hosted.lowered,
        rewritten,
        skin0_slots,
        base_look: false,
    })
}

#[cfg(test)]
mod tests;
