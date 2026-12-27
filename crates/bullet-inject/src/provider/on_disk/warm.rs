use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use super::{compose, late};
use crate::build::wadalign::{self, SlotKeys, kept};
use crate::error::InjectError;
use crate::pipeline::PipelineConfig;

static PLAN_GATE: Mutex<()> = Mutex::new(());

static ARMS: AtomicUsize = AtomicUsize::new(0);

pub(super) struct ArmInProgress;

impl ArmInProgress {
    pub(super) fn enter() -> Self {
        ARMS.fetch_add(1, Ordering::AcqRel);
        Self
    }
}

impl Drop for ArmInProgress {
    fn drop(&mut self) {
        ARMS.fetch_sub(1, Ordering::AcqRel);
    }
}

fn an_arm_runs() -> bool {
    ARMS.load(Ordering::Acquire) > 0
}

pub(super) fn plan_gate() -> MutexGuard<'static, ()> {
    PLAN_GATE.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WarmReport {
    pub entries: usize,
    pub placed: usize,
    pub hits: u64,
    pub misses: u64,
    pub own_ms: u64,
    pub reused: bool,
    pub kept: bool,
    pub staged: usize,
    pub learned: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WarmOutcome {
    Done(WarmReport),
    PatchOnDisk,
}

pub async fn warm_plan(
    config: &PipelineConfig,
    mods: &[String],
    cancel: Arc<AtomicBool>,
) -> Result<WarmOutcome, InjectError> {
    let game_dir = bullet_platform::paths::normalize_game_dir(&config.overlay_config.game_dir)
        .unwrap_or_else(|| config.overlay_config.game_dir.clone());
    let mods_dir = config.overlay_config.mods_dir.clone();
    let mods = mods.to_vec();
    tokio::task::spawn_blocking(move || {
        let store = kept::plans_folder();
        let (outcome, wads) = plan_ahead(store, &game_dir, &mods_dir, &mods, &cancel)?;
        Ok(match outcome {
            WarmOutcome::Done(report) => {
                WarmOutcome::Done(ready_files(report, &game_dir, &wads, &cancel))
            }
            WarmOutcome::PatchOnDisk => outcome,
        })
    })
    .await
    .map_err(|e| InjectError::Process(format!("wadalign warm task panicked: {e}")))?
}

pub async fn warm_spare(
    config: &PipelineConfig,
    mods: &[String],
    cancel: Arc<AtomicBool>,
) -> Result<WarmOutcome, InjectError> {
    let game_dir = bullet_platform::paths::normalize_game_dir(&config.overlay_config.game_dir)
        .unwrap_or_else(|| config.overlay_config.game_dir.clone());
    let mods_dir = config.overlay_config.mods_dir.clone();
    let mods = mods.to_vec();
    tokio::task::spawn_blocking(move || {
        plan_spare(kept::plans_folder(), &game_dir, &mods_dir, &mods, &cancel)
    })
    .await
    .map_err(|e| InjectError::Process(format!("wadalign spare warm task panicked: {e}")))?
}

pub fn warm_blocking(
    game_dir: &Path,
    mods_dir: &Path,
    mods: &[String],
    cancel: &AtomicBool,
) -> Result<WarmOutcome, InjectError> {
    plan_ahead(None, game_dir, mods_dir, mods, cancel).map(|(outcome, _)| outcome)
}

pub(super) fn plan_ahead(
    store: Option<&Path>,
    game_dir: &Path,
    mods_dir: &Path,
    mods: &[String],
    cancel: &AtomicBool,
) -> Result<(WarmOutcome, Vec<PathBuf>), InjectError> {
    let plan = |mods: &[String]| plan_one(store, game_dir, mods_dir, mods, cancel);
    let skins = late::without_name(mods)
        .filter(|_| !compose::is_planned(store, game_dir, mods_dir, mods, cancel));
    let Some(skins) = skins else {
        return plan(mods);
    };
    let job = late::start(game_dir, mods_dir, cancel)?;
    let interrupted = || cancel.load(Ordering::Relaxed) || an_arm_runs();
    let without = plan(&skins);
    let name = match &without {
        Ok((WarmOutcome::Done(_), _)) => job.wait(std::time::Duration::MAX, &interrupted),
        _ => late::Name::Missing,
    };
    if name == late::Name::Ready {
        return plan(mods);
    }
    if !an_arm_runs() {
        late::stop();
    }
    if name == late::Name::Interrupted {
        return Err(InjectError::Cancelled);
    }
    without
}

fn plan_one(
    store: Option<&Path>,
    game_dir: &Path,
    mods_dir: &Path,
    mods: &[String],
    cancel: &AtomicBool,
) -> Result<(WarmOutcome, Vec<PathBuf>), InjectError> {
    let gate = plan_gate();
    if patch_on_disk(game_dir, cancel)? {
        return Ok((WarmOutcome::PatchOnDisk, Vec::new()));
    }
    wadalign::stats::begin();
    let planned = super::plan::plan_or_load(store, game_dir, mods_dir, mods, cancel);
    let stats = wadalign::stats::finish();
    let planned = planned?;
    let gate = (!cancel.load(Ordering::Relaxed)).then_some(gate);
    let kept = planned.origin.keep_now(store);
    drop(gate);
    let report = WarmReport {
        entries: planned.entries,
        placed: planned.patch.slot_count(),
        hits: stats.align.mem_hits + stats.align.disk_hits,
        misses: stats.align.misses,
        own_ms: stats.step_ms(wadalign::stats::Step::Own),
        reused: planned.origin.is_kept(),
        kept,
        staged: 0,
        learned: 0,
    };
    let wads = planned.patch.wads.keys().cloned().collect();
    Ok((WarmOutcome::Done(report), wads))
}

fn patch_on_disk(game_dir: &Path, cancel: &AtomicBool) -> Result<bool, InjectError> {
    if cancel.load(Ordering::Relaxed) || an_arm_runs() {
        return Err(InjectError::Cancelled);
    }
    Ok(crate::ltf::sources::is_prepared()
        || patched_under(&wadalign::scan_unrestored(game_dir), game_dir))
}

pub(super) fn plan_spare(
    store: Option<&Path>,
    game_dir: &Path,
    mods_dir: &Path,
    mods: &[String],
    cancel: &AtomicBool,
) -> Result<WarmOutcome, InjectError> {
    let _gate = plan_gate();
    if patch_on_disk(game_dir, cancel)? {
        return Ok(WarmOutcome::PatchOnDisk);
    }
    let found = store.and_then(|dir| {
        let key = super::plan::current_key(game_dir, mods_dir, mods, cancel)?;
        Some((dir, key))
    });
    let Some((dir, key)) = found else {
        return Ok(WarmOutcome::Done(WarmReport::default()));
    };
    if kept::is_kept(dir, key) {
        return Ok(WarmOutcome::Done(WarmReport {
            reused: true,
            kept: true,
            ..WarmReport::default()
        }));
    }
    wadalign::stats::begin();
    let taken = SlotKeys::new();
    let planned = super::plan::plan_now(game_dir, mods_dir, mods, Some(key), &taken, cancel);
    let stats = wadalign::stats::finish();
    let (fresh, entries) = planned?;
    if cancel.load(Ordering::Relaxed) {
        return Err(InjectError::Cancelled);
    }
    let kept = fresh.key.is_some_and(|key| {
        matches!(
            kept::store_spare(dir, key, &fresh.patch),
            kept::Kept::Written(_) | kept::Kept::Present
        )
    });
    Ok(WarmOutcome::Done(WarmReport {
        entries,
        placed: fresh.patch.slot_count(),
        hits: stats.align.mem_hits + stats.align.disk_hits,
        misses: stats.align.misses,
        own_ms: stats.step_ms(wadalign::stats::Step::Own),
        kept,
        ..WarmReport::default()
    }))
}

fn ready_files(
    mut report: WarmReport,
    game_dir: &Path,
    wads: &[PathBuf],
    cancel: &AtomicBool,
) -> WarmReport {
    if super::game_is_running() {
        return report;
    }
    let stop = || cancel.load(Ordering::Relaxed) || an_arm_runs();
    report.staged = wadalign::staging::stage_missing(game_dir, wads, &stop);
    for wad in wads {
        if stop() {
            break;
        }
        report.learned += crate::ltf::sources::learn(std::slice::from_ref(wad));
    }
    report
}

pub(super) fn patched_under(dirty: &[PathBuf], game_dir: &Path) -> bool {
    dirty.iter().any(|wad| wad.starts_with(game_dir))
}
