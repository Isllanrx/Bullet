use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;

use tokio::sync::Mutex as AsyncMutex;
use tracing::{info, warn};

use super::{game_is_running, wait_for_game_exit};
use crate::{
    build::wadalign,
    injector::overlay_process::{LiveRestoreHook, OverlayProcess, PatcherSignal, ShutdownHook},
    ltf,
};

#[derive(Debug, Clone, Copy)]
pub(super) enum PatchMode {
    Staged,
    Empty,
}

#[derive(Default)]
struct OnDiskRestoreState {
    fully_restored: bool,
}

pub(super) fn build_session(
    game_dir: PathBuf,
    patch: Arc<wadalign::WadAlignPatch>,
    signal_rx: tokio::sync::mpsc::UnboundedReceiver<PatcherSignal>,
    mode: PatchMode,
) -> OverlayProcess {
    let restore_state = Arc::new(AsyncMutex::new(OnDiskRestoreState {
        fully_restored: patch.is_empty(),
    }));
    let live_restored = Arc::new(AtomicBool::new(false));
    let live_restore_hook = match mode {
        PatchMode::Staged if !patch.is_empty() => Some(make_settle_hook(
            game_dir.clone(),
            Arc::clone(&restore_state),
            Arc::clone(&live_restored),
        )),
        _ => None,
    };
    let shutdown_hook = make_shutdown_hook(game_dir, patch, restore_state, mode);
    let overlay = OverlayProcess::from_managed_session(signal_rx, None, Some(shutdown_hook));
    match live_restore_hook {
        Some(hook) => overlay.with_live_restore(hook, live_restored),
        None => overlay,
    }
}

fn make_settle_hook(
    game_dir: PathBuf,
    state: Arc<AsyncMutex<OnDiskRestoreState>>,
    restored_flag: Arc<AtomicBool>,
) -> LiveRestoreHook {
    Box::new(move || {
        Box::pin(async move {
            let mut guard = state.lock().await;
            if guard.fully_restored {
                return true;
            }
            let started = std::time::Instant::now();
            let game_seen_at = SystemTime::now();
            let all = ltf::sources::settle_when_ready(&game_dir, game_seen_at).await;
            if all {
                guard.fully_restored = true;
                restored_flag.store(true, Ordering::SeqCst);
            }
            info!(
                all_restored = all,
                elapsed_ms = started.elapsed().as_millis(),
                "on-disk live file restore finished; the prepared copies stay open until the game exits"
            );
            all
        })
    })
}

fn make_shutdown_hook(
    game_dir: PathBuf,
    patch: Arc<wadalign::WadAlignPatch>,
    restore_state: Arc<AsyncMutex<OnDiskRestoreState>>,
    mode: PatchMode,
) -> ShutdownHook {
    Box::new(move || {
        Box::pin(async move {
            let mut guard = restore_state.lock().await;
            let waited = std::time::Instant::now();
            if game_is_running() {
                info!(
                    "Game still running; waiting for it to exit before the final on-disk cleanup"
                );
                if !wait_for_game_exit().await {
                    warn!(
                        waited_ms = waited.elapsed().as_millis(),
                        "The game outlived the wait; the remaining patch stays for the next startup"
                    );
                    return;
                }
            }
            let waited_ms = waited.elapsed().as_millis();
            match mode {
                PatchMode::Staged => {
                    finish_staged(&game_dir, &patch, &mut guard, waited_ms).await;
                }
                PatchMode::Empty => {}
            }
        })
    })
}

async fn finish_staged(
    game_dir: &std::path::Path,
    patch: &Arc<wadalign::WadAlignPatch>,
    guard: &mut OnDiskRestoreState,
    waited_ms: u128,
) {
    if !guard.fully_restored {
        let restored = tokio::task::spawn_blocking(ltf::sources::recover_pending).await;
        match restored {
            Ok(n) => {
                guard.fully_restored = true;
                info!(
                    restored = n,
                    waited_ms, "Original game files put back after the match"
                );
            }
            Err(e) => warn!(
                err = %e,
                "Restore task panicked; the originals stay for the next startup"
            ),
        }
    }
    let dir = game_dir.to_path_buf();
    let patch_bg = Arc::clone(patch);
    match tokio::task::spawn_blocking(move || wadalign::staging::reset_sources(&dir, &patch_bg))
        .await
    {
        Ok(n) => info!(
            wads = n,
            "Prepared game files are clean again and ready for the next match"
        ),
        Err(e) => {
            warn!(err = %e, "Cleanup task panicked; the files are prepared again before the next match")
        }
    }
}
