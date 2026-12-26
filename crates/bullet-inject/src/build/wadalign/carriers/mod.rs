mod closure;
mod spread;
mod wanted;

use super::borrow::{self, BorrowPass};
use super::content::{KEPT_CAP, capped};
use super::host_index::{HostIndex, is_map_wad_path};
use super::plan::{self, ModEntry, PlanOutcome};
use super::stats::{self, Clock, Step, entry_name};
use crate::build::overlay_builder::get_or_index_game;
use crate::error::InjectError;
use closure::{Carrier, Found};
use spread::Spread;
use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Instant;
use tracing::info;
use wanted::{Wanted, is_bin};

const TRIES_BEFORE_NO_CARRIER: usize = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lost {
    OnlyInRootBin,
    InNoLoadedBin,
    BinNotWritable,
    NoFreeSlot,
    InTooManyArchives,
}

#[derive(Debug, Default)]
struct Outcome {
    carriers: Vec<String>,
    wanted: usize,
    placed: usize,
    reduced: usize,
    in_own_slot: usize,
    lost: Vec<(String, Lost)>,
}

pub fn run(
    game_dir: &Path,
    hosts: &HostIndex,
    entries: &mut Vec<ModEntry>,
    first: PlanOutcome,
    cancel: &AtomicBool,
) -> Result<BorrowPass, InjectError> {
    let started = Instant::now();
    let (pass, outcome) = plan_with_game_bins(game_dir, hosts, entries, first, cancel)?;
    if outcome.wanted > 0 || !outcome.lost.is_empty() {
        let lost = outcome.lost.len();
        info!(
            carriers = outcome.carriers.len(),
            wanted = outcome.wanted,
            placed = outcome.placed,
            reduced = outcome.reduced,
            in_own_slot = outcome.in_own_slot,
            lost,
            lost_files = ?capped(outcome.lost, KEPT_CAP).0,
            elapsed_ms = started.elapsed().as_millis(),
            "Game BINs repointed at the mod files that no BIN of the mod names"
        );
    }
    Ok(pass)
}

fn plan_with_game_bins(
    game_dir: &Path,
    hosts: &HostIndex,
    entries: &mut Vec<ModEntry>,
    mut first: PlanOutcome,
    cancel: &AtomicBool,
) -> Result<(BorrowPass, Outcome), InjectError> {
    let mut clock = Clock::start();
    let spread = Spread::of(hosts, entries);
    let mut kept_out = spread.take_back(entries, &mut first);
    let wanted = Wanted::of(hosts, entries, &first.overflow);
    let mut found = Found::default();
    for (path, archive) in &wanted.archives {
        let mod_bins = &wanted.mod_bins;
        closure::search(path, archive, mod_bins, entries, &mut found, cancel)?;
    }
    for entry in entries.iter_mut().filter(|entry| entry.path.is_empty()) {
        if let Some(path) = found.paths.get(&entry.hash) {
            entry.path.clone_from(path);
        }
    }
    let mut blocked = drop_unwritable(game_dir, hosts, &mut found.carriers)?;
    clock.lap(Step::Carriers);
    stats::record(|s| {
        s.carrier_bins = found.carriers.len() as u64;
        s.carrier_reads = found.reads;
    });
    let (mut pass, used) = borrow_with(
        hosts,
        entries,
        first,
        &found,
        &mut blocked,
        &spread,
        (game_dir, cancel),
    )?;
    kept_out.extend(spread.take_back(entries, &mut pass.plan));
    let mut outcome = outcome_of(hosts, entries, &pass, &found, &blocked, used);
    for entry in entries.iter() {
        if kept_out.remove(&entry.hash)
            && !found.wanted.contains(&entry.hash)
            && !pass.plan.placed_entries.contains(&entry.hash)
        {
            let lost = (entry_name(entry), Lost::InTooManyArchives);
            outcome.lost.push(lost);
        }
    }
    stats::record(|s| {
        s.carrier_reduced = outcome.reduced as u64;
        s.carrier_lost = outcome
            .lost
            .iter()
            .map(|(name, why)| format!("{name} {why:?}"))
            .collect();
    });
    Ok((pass, outcome))
}

fn drop_unwritable(
    game_dir: &Path,
    hosts: &HostIndex,
    carriers: &mut Vec<Carrier>,
) -> Result<BTreeSet<u64>, InjectError> {
    let mut blocked = BTreeSet::new();
    if carriers.is_empty() {
        return Ok(blocked);
    }
    let game = get_or_index_game(game_dir)?;
    let writable: HashMap<u64, BTreeSet<&Path>> = {
        let hashes: BTreeSet<u64> = carriers.iter().map(|c| c.entry.hash).collect();
        let mut found: HashMap<u64, BTreeSet<&Path>> = HashMap::new();
        for slot in hosts.values().flatten() {
            if !slot.shared && hashes.contains(&slot.path_hash) {
                found
                    .entry(slot.path_hash)
                    .or_default()
                    .insert(&slot.wad_path);
            }
        }
        found
    };
    carriers.retain(|carrier| {
        let hash = carrier.entry.hash;
        let in_maps = game
            .values()
            .filter(|wad| is_map_wad_path(&wad.path) && wad.contains(hash))
            .map(|wad| wad.path.as_path());
        let mut copies = in_maps.chain(carrier.entry.game_wad.as_deref());
        let slots = writable.get(&hash);
        let fits = copies.all(|copy| slots.is_some_and(|slots| slots.contains(copy)));
        if !fits {
            blocked.extend(&carrier.names);
        }
        fits
    });
    Ok(blocked)
}

fn borrow_with(
    hosts: &HostIndex,
    entries: &mut Vec<ModEntry>,
    mut attempt: PlanOutcome,
    found: &Found,
    blocked: &mut BTreeSet<u64>,
    spread: &Spread,
    (game_dir, cancel): (&Path, &AtomicBool),
) -> Result<(BorrowPass, Vec<String>), InjectError> {
    let own = entries.len();
    let mod_bins: Vec<(usize, ModEntry)> = if found.carriers.is_empty() {
        Vec::new()
    } else {
        let numbered = entries.iter().enumerate();
        numbered
            .filter(|(_, entry)| is_bin(entry))
            .map(|(index, entry)| (index, entry.clone()))
            .collect()
    };
    let taken = attempt.used.clone();
    let mut tries = 0;
    loop {
        let carriers: Vec<&Carrier> = found
            .carriers
            .iter()
            .filter(|carrier| !carrier.names.is_subset(blocked))
            .collect();
        if carriers.is_empty() {
            let pass = borrow::run_in(Some(game_dir), hosts, entries, attempt, cancel)?;
            return Ok((pass, Vec::new()));
        }
        tries += 1;
        let (held, asked) = attempt
            .overflow
            .into_iter()
            .partition(|&index| blocked.contains(&entries[index].hash));
        attempt.overflow = asked;
        for carrier in &carriers {
            attempt.placed_entries.insert(carrier.entry.hash);
            entries.push(carrier.entry.clone());
        }
        let mut pass = borrow::run_in(Some(game_dir), hosts, entries, attempt, cancel)?;
        let changed: Vec<String> = entries
            .drain(own..)
            .zip(&carriers)
            .filter(|(now, carrier)| now.checksum != carrier.entry.checksum)
            .map(|(now, _)| now.path)
            .collect();
        let placed = &mut pass.plan.placed_entries;
        let failed: Vec<&Carrier> = carriers
            .into_iter()
            .filter(|carrier| !placed.remove(&carrier.entry.hash))
            .collect();
        if failed.is_empty() {
            pass.rewritten = pass.rewritten.saturating_sub(changed.len());
            settle_held(hosts, entries, held, &mut pass);
            return Ok((pass, changed));
        }
        for carrier in &failed {
            blocked.extend(&carrier.names);
        }
        if tries >= TRIES_BEFORE_NO_CARRIER {
            blocked.extend(found.carriers.iter().flat_map(|carrier| &carrier.names));
        }
        for (index, entry) in &mod_bins {
            entries[*index].clone_from(entry);
        }
        attempt = plan::compute(hosts, entries, cancel)?;
        spread.take_back(entries, &mut attempt);
        attempt.used.extend(taken.iter().cloned());
    }
}

fn settle_held(hosts: &HostIndex, entries: &[ModEntry], held: Vec<usize>, pass: &mut BorrowPass) {
    for index in held {
        let entry = &entries[index];
        let state = &mut pass.plan;
        if let Some(placed) = plan::place_own_slot(hosts, entry, index, &mut state.used, true) {
            state.placements.extend(placed);
            state.placed_entries.insert(entry.hash);
            pass.lowered += 1;
        } else if hosts
            .values()
            .flatten()
            .any(|slot| slot.path_hash == entry.hash && !slot.shared)
        {
            state.overflow.push(index);
        } else {
            pass.unreferenced.insert(entry.hash);
        }
    }
}

fn outcome_of(
    hosts: &HostIndex,
    entries: &[ModEntry],
    pass: &BorrowPass,
    found: &Found,
    blocked: &BTreeSet<u64>,
    carriers: Vec<String>,
) -> Outcome {
    let mut outcome = Outcome {
        carriers,
        wanted: found.wanted.len(),
        ..Outcome::default()
    };
    let named: BTreeSet<u64> = found
        .carriers
        .iter()
        .flat_map(|carrier| carrier.names.iter().copied())
        .collect();
    let asked: HashMap<u64, &ModEntry> = entries
        .iter()
        .filter(|entry| found.wanted.contains(&entry.hash))
        .map(|entry| (entry.hash, entry))
        .collect();
    let room: HashMap<u64, usize> = hosts
        .values()
        .flatten()
        .map(|slot| (slot.path_hash, slot.spec.usz))
        .collect();
    for hash in &found.wanted {
        let Some(entry) = asked.get(hash) else {
            continue;
        };
        if let Some(target) = pass.redirects.get(hash) {
            let whole = room.get(&target.path_hash) >= Some(&entry.uncompressed_size);
            outcome.placed += 1;
            outcome.reduced += usize::from(!whole);
            continue;
        }
        if pass.plan.placed_entries.contains(hash) {
            outcome.in_own_slot += 1;
            continue;
        }
        let reason = if blocked.contains(hash) {
            Lost::BinNotWritable
        } else if named.contains(hash) {
            Lost::NoFreeSlot
        } else if found.in_root_bin.contains(hash) {
            Lost::OnlyInRootBin
        } else {
            Lost::InNoLoadedBin
        };
        outcome.lost.push((entry_name(entry), reason));
    }
    outcome
}

#[cfg(test)]
mod tests;
