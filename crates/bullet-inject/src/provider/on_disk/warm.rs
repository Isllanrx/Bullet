use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::build::wadalign;
use crate::error::InjectError;
use crate::pipeline::PipelineConfig;

static PLAN_GATE: Mutex<()> = Mutex::new(());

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
    tokio::task::spawn_blocking(move || warm_blocking(&game_dir, &mods_dir, &mods, &cancel))
        .await
        .map_err(|e| InjectError::Process(format!("wadalign warm task panicked: {e}")))?
}

pub fn warm_blocking(
    game_dir: &Path,
    mods_dir: &Path,
    mods: &[String],
    cancel: &AtomicBool,
) -> Result<WarmOutcome, InjectError> {
    let _gate = plan_gate();
    if cancel.load(Ordering::Relaxed) {
        return Err(InjectError::Cancelled);
    }
    if patched_under(&wadalign::scan_unrestored(game_dir), game_dir) {
        return Ok(WarmOutcome::PatchOnDisk);
    }
    wadalign::stats::begin();
    let planned =
        super::collect_overlay_entries(game_dir, mods_dir, mods, cancel).and_then(|entries| {
            wadalign::plan_and_borrow(game_dir, &entries, cancel).map(|(_, _, pass)| {
                (
                    entries.len(),
                    pass.plan.placements.len() + pass.borrowed.len(),
                )
            })
        });
    let stats = wadalign::stats::finish();
    let (entries, placed) = planned?;
    Ok(WarmOutcome::Done(WarmReport {
        entries,
        placed,
        hits: stats.align.mem_hits + stats.align.disk_hits,
        misses: stats.align.misses,
        own_ms: stats.step_ms(wadalign::stats::Step::Own),
    }))
}

pub(super) fn patched_under(dirty: &[PathBuf], game_dir: &Path) -> bool {
    dirty.iter().any(|wad| wad.starts_with(game_dir))
}
