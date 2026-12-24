use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::build::wadalign::stats::{Failure, failures_so_far};
use crate::build::wadalign::{self, WadAlignPatch, kept};
use crate::error::InjectError;
use crate::ltf;

#[derive(Debug, Clone, Copy)]
pub(super) struct Origin {
    pub(super) kept: bool,
    key: Option<kept::PlanKey>,
}

impl Origin {
    pub(super) fn keep_now(&self, store: Option<&Path>, patch: &WadAlignPatch) -> bool {
        match (store, self.key) {
            (Some(dir), Some(key)) if !self.kept => matches!(
                kept::store(dir, key, patch),
                kept::Kept::Written(_) | kept::Kept::Present
            ),
            _ => self.kept,
        }
    }

    pub(super) fn keep_later(&self, patch: &Arc<WadAlignPatch>) {
        let (false, Some(key), Some(dir)) = (self.kept, self.key, kept::plans_folder()) else {
            return;
        };
        let patch = Arc::clone(patch);
        let write = move || {
            kept::store(dir, key, &patch);
        };
        match tokio::runtime::Handle::try_current() {
            Ok(runtime) => drop(runtime.spawn_blocking(write)),
            Err(_) => write(),
        }
    }

    pub(super) fn forget(&self) {
        if let (true, Some(key), Some(dir)) = (self.kept, self.key, kept::plans_folder()) {
            kept::forget(dir, key);
        }
    }
}

pub(super) struct KeepOnDrop {
    origin: Origin,
    patch: Arc<WadAlignPatch>,
    at_fault: bool,
}

impl KeepOnDrop {
    pub(super) fn new(origin: Origin, patch: &Arc<WadAlignPatch>) -> Self {
        Self {
            origin,
            patch: Arc::clone(patch),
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
            self.origin.keep_later(&self.patch);
        }
    }
}

pub(super) struct Planned {
    pub(super) patch: WadAlignPatch,
    pub(super) entries: usize,
    pub(super) origin: Origin,
}

fn current_key(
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
    let key = store.and_then(|_| current_key(game_dir, mods_dir, mods, cancel));
    if cancel.load(Ordering::Relaxed) {
        return Err(InjectError::Cancelled);
    }
    if let (Some(dir), Some(key)) = (store, key)
        && let Some(patch) = kept::load(dir, key, game_dir)
    {
        return Ok(Planned {
            patch,
            entries: 0,
            origin: Origin {
                kept: true,
                key: Some(key),
            },
        });
    }
    let unread = unread_so_far();
    let entries = super::collect_overlay_entries(game_dir, mods_dir, mods, cancel)?;
    let patch = wadalign::build_patch(game_dir, &entries, cancel)?;
    let whole = unread_so_far() == unread;
    let key = key.filter(|planned_for| {
        whole && current_key(game_dir, mods_dir, mods, cancel) == Some(*planned_for)
    });
    Ok(Planned {
        patch,
        entries: entries.len(),
        origin: Origin { kept: false, key },
    })
}
