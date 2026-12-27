use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::build::wadalign::stats::{Failure, failures_so_far};
use crate::build::wadalign::{self, SlotKeys, WadAlignPatch, kept};
use crate::error::InjectError;
use crate::ltf;

use super::compose;

#[derive(Debug, Clone)]
pub(super) struct Fresh {
    pub(super) key: Option<kept::PlanKey>,
    pub(super) patch: Arc<WadAlignPatch>,
    pub(super) short_of_donors: bool,
}

#[derive(Debug, Clone, Default)]
pub(super) struct Origin {
    pub(super) read: Vec<kept::PlanKey>,
    pub(super) fresh: Vec<Fresh>,
}

impl Origin {
    pub(super) fn is_kept(&self) -> bool {
        self.fresh.is_empty()
    }

    pub(super) fn keep_now(&self, store: Option<&Path>) -> bool {
        let stored = |plan: &Fresh| match (store, plan.key) {
            (Some(dir), Some(key)) => matches!(
                kept::store(dir, key, &plan.patch),
                kept::Kept::Written(_) | kept::Kept::Present
            ),
            _ => false,
        };
        self.fresh.iter().filter(|plan| !stored(plan)).count() == 0
    }

    pub(super) fn keep_later(&self) {
        let Some(dir) = kept::plans_folder().filter(|_| !self.is_kept()) else {
            return;
        };
        let origin = self.clone();
        let write = move || {
            origin.keep_now(Some(dir));
        };
        match tokio::runtime::Handle::try_current() {
            Ok(runtime) => drop(runtime.spawn_blocking(write)),
            Err(_) => write(),
        }
    }

    pub(super) fn forget(&self) {
        if let Some(dir) = kept::plans_folder() {
            self.read.iter().for_each(|key| kept::forget(dir, *key));
        }
    }
}

pub(super) struct KeepOnDrop {
    origin: Origin,
    at_fault: bool,
}

impl KeepOnDrop {
    pub(super) fn new(origin: Origin) -> Self {
        Self {
            origin,
            at_fault: false,
        }
    }

    pub(super) fn drop_plan(&mut self) {
        self.at_fault = true;
        self.origin.forget();
    }
}

impl Drop for KeepOnDrop {
    fn drop(&mut self) {
        if !self.at_fault {
            self.origin.keep_later();
        }
    }
}

pub(super) struct Planned {
    pub(super) patch: Arc<WadAlignPatch>,
    pub(super) entries: usize,
    pub(super) origin: Origin,
}

pub(super) fn current_key(
    game_dir: &Path,
    mods_dir: &Path,
    mods: &[String],
    cancel: &AtomicBool,
) -> Option<kept::PlanKey> {
    let originals_in_place = !ltf::sources::is_prepared()
        && !super::warm::patched_under(&wadalign::scan_unrestored(game_dir), game_dir);
    originals_in_place
        .then(|| kept::plan_key(game_dir, mods_dir, mods, &|| cancel.load(Ordering::Relaxed)))
        .flatten()
}

fn unread_so_far() -> u64 {
    failures_so_far(Failure::GameRead) + failures_so_far(Failure::GuardRead)
}

pub(super) fn does_not_fit(error: &InjectError) -> bool {
    use std::io::ErrorKind::{InvalidInput, UnexpectedEof};
    matches!(error, InjectError::Io(e) if matches!(e.kind(), InvalidInput | UnexpectedEof))
}

pub(super) fn plan_or_load(
    store: Option<&Path>,
    game_dir: &Path,
    mods_dir: &Path,
    mods: &[String],
    cancel: &AtomicBool,
) -> Result<Planned, InjectError> {
    plan_in_time(store, game_dir, mods_dir, mods, Duration::MAX, cancel)
}

pub(super) fn plan_in_time(
    store: Option<&Path>,
    game_dir: &Path,
    mods_dir: &Path,
    mods: &[String],
    patience: Duration,
    cancel: &AtomicBool,
) -> Result<Planned, InjectError> {
    let key = store.and_then(|_| current_key(game_dir, mods_dir, mods, cancel));
    if cancel.load(Ordering::Relaxed) {
        return Err(InjectError::Cancelled);
    }
    if let (Some(dir), Some(key)) = (store, key) {
        if let Some(patch) = kept::load(dir, key, game_dir) {
            return Ok(Planned {
                patch: Arc::new(patch),
                entries: 0,
                origin: Origin {
                    read: vec![key],
                    fresh: Vec::new(),
                },
            });
        }
        if let Some(planned) =
            compose::from_parts(dir, key, game_dir, mods_dir, mods, patience, cancel)?
        {
            return Ok(planned);
        }
    }
    let (fresh, entries) = plan_now(game_dir, mods_dir, mods, key, &SlotKeys::new(), cancel)?;
    Ok(Planned {
        patch: Arc::clone(&fresh.patch),
        entries,
        origin: Origin {
            read: Vec::new(),
            fresh: vec![fresh],
        },
    })
}

pub(super) fn plan_now(
    game_dir: &Path,
    mods_dir: &Path,
    mods: &[String],
    key: Option<kept::PlanKey>,
    taken: &SlotKeys,
    cancel: &AtomicBool,
) -> Result<(Fresh, usize), InjectError> {
    let unread = unread_so_far();
    let entries = super::collect_overlay_entries(game_dir, mods_dir, mods, cancel)?;
    let (patch, stats) = wadalign::build_patch(game_dir, &entries, taken, cancel)?;
    let whole = unread_so_far() == unread;
    let key = key.filter(|planned_for| {
        whole
            && !stats.base_look
            && current_key(game_dir, mods_dir, mods, cancel) == Some(*planned_for)
    });
    let fresh = Fresh {
        key,
        patch: Arc::new(patch),
        short_of_donors: !taken.is_empty() && stats.short_of_donors,
    };
    Ok((fresh, entries.len()))
}
