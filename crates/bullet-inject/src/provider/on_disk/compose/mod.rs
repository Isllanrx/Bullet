use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use tracing::{debug, info, warn};
use xxhash_rust::xxh3::Xxh3;

use super::plan::{Fresh, Origin, Planned, current_key, plan_now};
use crate::build::overlay_builder::independent_groups;
use crate::build::wadalign::patch::SlotPatch;
use crate::build::wadalign::{SlotKeys, WadAlignPatch, kept};
use crate::error::InjectError;

#[cfg(test)]
mod tests;

#[derive(Default)]
struct Sum {
    wads: HashMap<PathBuf, Vec<SlotPatch>>,
    taken: SlotKeys,
    keys: Vec<u64>,
}

impl Sum {
    fn has_room_for(&self, part: &WadAlignPatch) -> bool {
        slots_of(part).all(|slot| !self.taken.contains(&slot))
    }

    fn add(&mut self, part: WadAlignPatch) {
        self.taken.extend(slots_of(&part));
        self.keys.push(part.key);
        for (wad, slots) in part.wads {
            self.wads.entry(wad).or_default().extend(slots);
        }
    }

    fn into_patch(mut self) -> WadAlignPatch {
        self.keys.sort_unstable();
        let mut hasher = Xxh3::new();
        for key in &self.keys {
            hasher.update(&key.to_le_bytes());
        }
        for slots in self.wads.values_mut() {
            slots.sort_by_key(|slot| slot.data_offset);
        }
        WadAlignPatch {
            key: hasher.digest(),
            wads: self.wads,
        }
    }
}

fn slots_of(patch: &WadAlignPatch) -> impl Iterator<Item = (PathBuf, u64)> + '_ {
    patch
        .wads
        .iter()
        .flat_map(|(wad, slots)| slots.iter().map(|slot| (wad.clone(), slot.data_offset)))
}

pub(super) fn is_planned(
    store: Option<&Path>,
    game_dir: &Path,
    mods_dir: &Path,
    mods: &[String],
    cancel: &AtomicBool,
) -> bool {
    let Some(dir) = store else {
        return false;
    };
    let kept = |mods: &[String]| {
        current_key(game_dir, mods_dir, mods, cancel).is_some_and(|key| kept::is_kept(dir, key))
    };
    kept(mods)
        || independent_groups(game_dir, mods_dir, mods)
            .is_ok_and(|groups| groups.len() > 1 && groups.iter().all(|group| kept(group)))
}

pub(super) fn split_unplanned(
    store: &Path,
    game_dir: &Path,
    mods_dir: &Path,
    mods: &[String],
    cancel: &AtomicBool,
) -> Option<(Vec<String>, Vec<String>)> {
    let main = mods.first()?;
    let kept = |mods: &[String]| {
        current_key(game_dir, mods_dir, mods, cancel).is_some_and(|key| kept::is_kept(store, key))
    };
    let groups = independent_groups(game_dir, mods_dir, mods).ok()?;
    if groups.len() < 2 || kept(mods) {
        return None;
    }
    let later: Vec<String> = groups
        .into_iter()
        .filter(|group| !group.contains(main) && !kept(group))
        .flatten()
        .collect();
    let (later, now): (Vec<String>, Vec<String>) =
        mods.iter().cloned().partition(|name| later.contains(name));
    (!later.is_empty()).then_some((now, later))
}

pub(super) fn from_parts(
    store: &Path,
    whole: kept::PlanKey,
    game_dir: &Path,
    mods_dir: &Path,
    mods: &[String],
    cancel: &AtomicBool,
) -> Result<Option<Planned>, InjectError> {
    if mods.len() < 2 {
        return Ok(None);
    }
    let started = Instant::now();
    let groups = match independent_groups(game_dir, mods_dir, mods) {
        Ok(groups) if groups.len() > 1 => groups,
        Ok(_) => {
            debug!(mods = ?mods, "These mods change the same game archives; they are planned together");
            return Ok(None);
        }
        Err(e) => {
            warn!(mods = ?mods, error = %e, "The mods could not be told apart; they are planned together");
            return Ok(None);
        }
    };
    let (mut sum, mut origin) = (Sum::default(), Origin::default());
    let (mut missing, mut unkept, mut entries) = (Vec::new(), 0usize, 0usize);
    let mut settled = true;
    let mut failed = None;
    for group in &groups {
        let key = current_key(game_dir, mods_dir, group, cancel);
        if cancel.load(Ordering::Relaxed) {
            return Err(InjectError::Cancelled);
        }
        match key.and_then(|key| Some((key, kept::load(store, key, game_dir)?))) {
            Some((key, part)) if sum.has_room_for(&part) => {
                origin.read.push(key);
                sum.add(part);
            }
            other => {
                unkept += usize::from(other.is_some());
                missing.push((group, key));
            }
        }
    }
    for (group, key) in missing {
        let planned = plan_now(game_dir, mods_dir, group, key, &sum.taken, cancel);
        let (mut fresh, count) = match planned {
            Ok(planned) => planned,
            Err(error) => {
                if matches!(error, InjectError::Cancelled) || cancel.load(Ordering::Relaxed) {
                    origin.keep_later();
                    return Err(InjectError::Cancelled);
                }
                warn!(
                    mods = ?group,
                    error = %error,
                    "These mods could not be planned and were left out; the others apply"
                );
                settled = false;
                failed.get_or_insert(error);
                continue;
            }
        };
        settled &= fresh.key.is_some();
        fresh.key = fresh.key.filter(|_| !fresh.short_of_donors);
        if !sum.has_room_for(&fresh.patch) {
            info!(mods = ?mods, group = ?group, "Two mods write the same place in a game archive; they are planned together");
            origin.keep_later();
            return Ok(None);
        }
        sum.add(WadAlignPatch {
            key: fresh.patch.key,
            wads: fresh.patch.wads.clone(),
        });
        entries += count;
        unkept += usize::from(fresh.patch.is_empty() || fresh.short_of_donors);
        origin.fresh.push(fresh);
    }
    if let Some(error) = failed
        && origin.read.is_empty()
        && origin.fresh.is_empty()
    {
        return Err(error);
    }
    let patch = Arc::new(sum.into_patch());
    info!(
        parts = groups.len(),
        reused = origin.read.len(),
        planned = origin.fresh.len(),
        unkept,
        slots = patch.slot_count(),
        wads = patch.wads.len(),
        elapsed_ms = started.elapsed().as_millis(),
        "The patch was put together from one plan for each independent mod"
    );
    if unkept > 0 && settled {
        origin.fresh.retain(|plan| !plan.short_of_donors);
        origin.fresh.push(Fresh {
            key: Some(whole),
            patch: Arc::clone(&patch),
            short_of_donors: false,
        });
    }
    Ok(Some(Planned {
        patch,
        entries,
        origin,
    }))
}
