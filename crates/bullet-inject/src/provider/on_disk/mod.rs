mod restore;
pub mod warm;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::sync::mpsc;
use tracing::{debug, error, info, warn};

use crate::{
    build::wadalign,
    error::InjectError,
    injector::overlay_process::{OverlayProcess, PatcherSignal},
    ltf,
    pipeline::PipelineConfig,
};

pub async fn spawn_on_disk(
    config: &PipelineConfig,
    mods: &[String],
    _state_tx: Option<bullet_core::state::StateSender>,
) -> Result<OverlayProcess, InjectError> {
    let game_dir = bullet_platform::paths::normalize_game_dir(&config.overlay_config.game_dir)
        .unwrap_or_else(|| config.overlay_config.game_dir.clone());
    let mods_dir = config.overlay_config.mods_dir.clone();
    let mods = mods.to_vec();
    let started = std::time::Instant::now();
    info!(
        step = "start",
        mods = ?mods,
        game_dir = %game_dir.display(),
        "on-disk arming started"
    );

    if game_is_running() {
        wait_briefly_for_exiting_game().await;
    }
    refuse_running_game(
        "guard_before_planning",
        "the game is already running and holds its WAD files open; an on-disk patch is only written before the game starts",
    )?;
    restore_previous_patch(&game_dir);

    let (signal_tx, signal_rx) = mpsc::unbounded_channel::<PatcherSignal>();
    let patch = plan_patch(game_dir.clone(), mods_dir, mods).await?;
    if patch.is_empty() {
        warn!(
            step = "plan_patch",
            "on-disk patch is empty; no WAD host slots found for the requested mods"
        );
    }

    refuse_running_game(
        "guard_before_writing",
        "the game started while the patch was being planned; it has already read its WAD files, so writing now would only leave them patched for nothing",
    )?;

    let patch = Arc::new(patch);
    let mode = arm_patch(game_dir.clone(), Arc::clone(&patch)).await?;
    let _ = signal_tx.send(PatcherSignal::Armed); // ignore-ok: unbounded channel; receiver lives in OverlayProcess returned below
    let _ = signal_tx.send(PatcherSignal::Hooked); // ignore-ok: same
    info!(
        step = "armed",
        slots = patch.slot_count(),
        staged = matches!(mode, restore::PatchMode::Staged),
        elapsed_ms = started.elapsed().as_millis(),
        "on-disk arming complete"
    );
    Ok(restore::build_session(game_dir, patch, signal_rx, mode))
}

const SOURCES_NOT_READY: &str = "the game files this skin needs are not prepared yet, so the skin is refused. Bullet prepares the shared archives while it loads the game at start.";

async fn arm_patch(
    game_dir: std::path::PathBuf,
    patch: Arc<wadalign::WadAlignPatch>,
) -> Result<restore::PatchMode, InjectError> {
    if patch.is_empty() {
        return Ok(restore::PatchMode::Empty);
    }
    let prepared = {
        let dir = game_dir.clone();
        let patch_bg = Arc::clone(&patch);
        tokio::task::spawn_blocking(move || wadalign::staging::prepare_sources(&dir, &patch_bg))
            .await
            .map_err(|e| InjectError::Process(format!("source preparation task panicked: {e}")))?
    };
    let pairs = match prepared {
        Ok(pairs) => pairs,
        Err(e) => {
            error!(
                step = "prepare_sources",
                err = %e,
                "Game files were not prepared"
            );
            Vec::new()
        }
    };
    if pairs.is_empty() {
        return Err(InjectError::Overlay(SOURCES_NOT_READY.to_owned()));
    }

    let wads = pairs.len();
    let armed = {
        let dir = game_dir.clone();
        tokio::task::spawn_blocking(move || ltf::sources::prepare(&dir, &pairs))
            .await
            .map_err(|e| InjectError::Process(format!("source placement task panicked: {e}")))?
    };
    match armed {
        Ok(armed_wads) => {
            info!(
                step = "prepare_sources",
                wads = armed_wads,
                "on-disk step done: the prepared game files are in place"
            );
            Ok(restore::PatchMode::Staged)
        }
        Err(e) => {
            error!(
                step = "prepare_sources",
                wads,
                err = %e,
                "Game files were not prepared; the skin is refused instead of applied"
            );
            let dir = game_dir.clone();
            let patch_bg = Arc::clone(&patch);
            if let Err(panic) = tokio::task::spawn_blocking(move || {
                wadalign::staging::reset_sources(&dir, &patch_bg)
            })
            .await
            {
                warn!(
                    err = %panic,
                    "Cleanup task panicked; the files are prepared again before the next match"
                );
            }
            Err(InjectError::Overlay(format!(
                "the game files this skin needs could not be prepared ({e}); the skin is refused instead of applied"
            )))
        }
    }
}

fn refuse_running_game(step: &'static str, reason: &str) -> Result<(), InjectError> {
    if game_is_running() {
        error!(
            step,
            "on-disk step refused: the game process already exists"
        );
        return Err(InjectError::Overlay(reason.to_owned()));
    }
    debug!(step, "on-disk step passed: no game process yet");
    Ok(())
}

fn restore_previous_patch(game_dir: &std::path::Path) {
    let started = std::time::Instant::now();
    if ltf::sources::is_prepared() {
        let restored = ltf::sources::recover_pending();
        warn!(
            step = "restore_previous",
            restored,
            recovery = true,
            "on-disk step done: files left prepared by an earlier match were put back"
        );
    }
    match wadalign::restore_from_disk(game_dir) {
        Ok(0) => debug!(
            step = "restore_previous",
            elapsed_ms = started.elapsed().as_millis(),
            "on-disk step done: no patch left by an earlier match"
        ),
        Ok(n) => warn!(
            step = "restore_previous",
            elapsed_ms = started.elapsed().as_millis(),
            restored = n,
            recovery = true,
            "on-disk step done: patch left by an earlier match restored"
        ),
        Err(e) => warn!(
            step = "restore_previous",
            elapsed_ms = started.elapsed().as_millis(),
            recovery = true,
            err = %e,
            "on-disk step degraded: patch left by an earlier match not restored"
        ),
    }
}

struct CancelOnDrop(Arc<AtomicBool>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

async fn plan_patch(
    game_dir: std::path::PathBuf,
    mods_dir: std::path::PathBuf,
    mods: Vec<String>,
) -> Result<wadalign::WadAlignPatch, InjectError> {
    let started = std::time::Instant::now();
    let cancel = Arc::new(AtomicBool::new(false));
    let _cancel_guard = CancelOnDrop(Arc::clone(&cancel));
    let (result, stats) = tokio::task::spawn_blocking({
        let game_dir = game_dir.clone();
        let cancel = Arc::clone(&cancel);
        move || {
            let waiting = std::time::Instant::now();
            let _gate = warm::plan_gate();
            let waited_ms = u64::try_from(waiting.elapsed().as_millis()).unwrap_or(u64::MAX);
            if waited_ms >= 50 {
                info!(
                    step = "plan_patch",
                    waited_ms, "on-disk plan waited for a pick warm-up to finish its current step"
                );
            }
            wadalign::stats::begin();
            let result = collect_overlay_entries(&game_dir, &mods_dir, &mods, &cancel)
                .and_then(|entries| wadalign::build_patch(&game_dir, &entries, &cancel));
            (result, wadalign::stats::finish())
        }
    })
    .await
    .map_err(|e| InjectError::Process(format!("wadalign build task panicked: {e}")))?;
    let elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    match &result {
        Ok(patch) => stats.log_planned(elapsed_ms, patch.slot_count(), patch.wads.len()),
        Err(e) => stats.log_failed(elapsed_ms, e),
    }
    result
}

const EXIT_POLL: std::time::Duration = std::time::Duration::from_secs(2);
const EXIT_WAIT: std::time::Duration = std::time::Duration::from_secs(60 * 60);
const RECONNECT_EXIT_POLL: std::time::Duration = std::time::Duration::from_millis(200);
const RECONNECT_EXIT_WAIT: std::time::Duration = std::time::Duration::from_secs(3);

async fn wait_briefly_for_exiting_game() {
    let started = std::time::Instant::now();
    let mut timed_out = true;
    while timed_out && started.elapsed() < RECONNECT_EXIT_WAIT {
        tokio::time::sleep(RECONNECT_EXIT_POLL).await;
        timed_out = game_is_running();
    }
    info!(
        step = "wait_exiting_game",
        waited_ms = started.elapsed().as_millis(),
        timed_out,
        "on-disk step done: waited for the previous game process to exit"
    );
}

async fn wait_for_game_exit() -> bool {
    let deadline = std::time::Instant::now() + EXIT_WAIT;
    while std::time::Instant::now() < deadline {
        tokio::time::sleep(EXIT_POLL).await;
        if !game_is_running() {
            return true;
        }
    }
    false
}

static LISTING_FAILS: AtomicBool = AtomicBool::new(false);

fn game_is_running() -> bool {
    match bullet_platform::process::ProcessFinder::find_any_process(
        &bullet_platform::game_version::GAME_EXES,
    ) {
        Ok(found) => {
            if LISTING_FAILS.swap(false, Ordering::Relaxed) {
                info!("Process listing works again; the game process is checked normally");
            }
            found.is_some()
        }
        Err(e) => {
            if !LISTING_FAILS.swap(true, Ordering::Relaxed) {
                warn!(error = %e, "Process listing failed; the game is treated as not running until it works again");
            }
            false
        }
    }
}

fn collect_overlay_entries(
    game_dir: &std::path::Path,
    mods_dir: &std::path::Path,
    mods: &[String],
    cancel: &AtomicBool,
) -> Result<Vec<wadalign::WadAlignInput>, InjectError> {
    let planned = crate::overlay_builder::plan_entries(game_dir, mods_dir, mods, cancel)?;
    let mut clock = wadalign::stats::Clock::start();
    let decoded: Vec<(u64, Vec<u8>)> = planned
        .iter()
        .filter_map(|e| e.decoded().map(|data| (e.path_hash, data)))
        .collect();
    let undecodable = planned.len() - decoded.len();
    let known_paths = crate::build::wadalign::borrow::scan_decoded(&decoded).paths;
    drop(decoded);
    let inputs = to_align_inputs(planned, &known_paths, undecodable);
    clock.lap(wadalign::stats::Step::Decode);
    inputs
}

fn to_align_inputs(
    planned: Vec<crate::overlay_builder::OverlayEntry>,
    known_paths: &std::collections::HashMap<u64, String>,
    undecodable: usize,
) -> Result<Vec<wadalign::WadAlignInput>, InjectError> {
    let mut entries = Vec::with_capacity(planned.len());
    let mut unnamed = 0usize;
    for entry in planned {
        let compression = bullet_wad::CompressionType::from_type_byte(entry.kind).map_err(|e| {
            InjectError::Overlay(format!(
                "mod entry {:016x} has an unknown compression type {}: {e}",
                entry.path_hash, entry.kind
            ))
        })?;
        let uncompressed_size = usize::try_from(entry.uncompressed_size).map_err(|_| {
            InjectError::Overlay(format!(
                "mod entry {:016x} declares {} uncompressed bytes",
                entry.path_hash, entry.uncompressed_size
            ))
        })?;
        let named = entry
            .path
            .filter(|p| !p.is_empty())
            .or_else(|| known_paths.get(&entry.path_hash).cloned());
        if named.is_none() {
            unnamed += 1;
        }
        entries.push(wadalign::WadAlignInput {
            path: named.unwrap_or_default(),
            data: entry.data,
            path_hash: Some(entry.path_hash),
            wad_relpath: Some(entry.wad_relpath),
            compression,
            uncompressed_size,
            checksum: entry.checksum,
        });
    }
    info!(
        changed = entries.len(),
        unnamed,
        undecodable,
        "Mod entries planned in memory; no overlay WAD is written for an on-disk patch"
    );
    Ok(entries)
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod warm_tests;
