use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex as StdMutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use tokio::sync::Mutex as AsyncMutex;
use tracing::{error, info, warn};

use super::{game_is_running, wait_for_game_exit};
use crate::{
    build::wadalign,
    error::InjectError,
    injector::overlay_process::{LiveRestoreHook, OverlayProcess, PatcherSignal, ShutdownHook},
    ltf,
};

#[derive(Debug, Clone, Copy)]
pub(super) enum PatchMode {
    Staged,
    Empty,
}

const SOURCES_NOT_READY: &str = "the game files this skin needs are not prepared yet, so the skin is refused. Bullet prepares the shared archives while it loads the game at start.";

static PLACEMENT: StdMutex<()> = StdMutex::new(());
static PENDING_UNDO: AtomicUsize = AtomicUsize::new(0);
const GAME_CHECK_EVERY: Duration = Duration::from_millis(500);
const UNDO_POLL: Duration = Duration::from_millis(25);
const UNDO_WAIT_LIMIT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Handoff {
    Running,
    Abandoned,
    Placed,
    Claimed,
}

pub(super) struct Refusal {
    pub(super) error: InjectError,
    pub(super) plan_at_fault: bool,
}

impl From<InjectError> for Refusal {
    fn from(error: InjectError) -> Self {
        Self {
            error,
            plan_at_fault: false,
        }
    }
}

enum Placement {
    Armed(usize),
    NotReady,
    Unwritten(bool),
    Abandoned,
    Refused(String),
}

fn lock<T>(mutex: &StdMutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

struct PlacementClaim {
    handoff: Arc<StdMutex<Handoff>>,
    game_dir: PathBuf,
    patch: Arc<wadalign::WadAlignPatch>,
}

impl PlacementClaim {
    fn claim(&self) {
        *lock(&self.handoff) = Handoff::Claimed;
    }
}

impl Drop for PlacementClaim {
    fn drop(&mut self) {
        let mut handoff = lock(&self.handoff);
        match *handoff {
            Handoff::Running => *handoff = Handoff::Abandoned,
            Handoff::Placed => {
                *handoff = Handoff::Claimed;
                drop(handoff);
                let dir = self.game_dir.clone();
                let patch = Arc::clone(&self.patch);
                let undo = move || {
                    let serial = lock(&PLACEMENT);
                    undo_placement(&dir, &patch);
                    PENDING_UNDO.fetch_sub(1, Ordering::AcqRel);
                    drop(serial);
                };
                PENDING_UNDO.fetch_add(1, Ordering::AcqRel);
                match tokio::runtime::Handle::try_current() {
                    Ok(runtime) => drop(runtime.spawn_blocking(undo)),
                    Err(_) => undo(),
                }
            }
            Handoff::Abandoned | Handoff::Claimed => {}
        }
    }
}

pub(super) async fn wait_for_placement() {
    let waited = tokio::task::spawn_blocking(|| {
        let started = Instant::now();
        loop {
            let serial = lock(&PLACEMENT);
            if PENDING_UNDO.load(Ordering::Acquire) == 0 {
                return true;
            }
            drop(serial);
            if started.elapsed() >= UNDO_WAIT_LIMIT {
                return false;
            }
            std::thread::sleep(UNDO_POLL);
        }
    })
    .await;
    match waited {
        Ok(true) => {}
        Ok(false) => {
            warn!("An abandoned placement was not undone in time; this arm goes on without it")
        }
        Err(e) => {
            warn!(err = %e, "Waiting for an earlier placement failed; this arm goes on without it")
        }
    }
}

pub(super) async fn arm_patch(
    game_dir: PathBuf,
    patch: Arc<wadalign::WadAlignPatch>,
) -> Result<PatchMode, Refusal> {
    if patch.is_empty() {
        return Ok(PatchMode::Empty);
    }
    let handoff = Arc::new(StdMutex::new(Handoff::Running));
    let claim = PlacementClaim {
        handoff: Arc::clone(&handoff),
        game_dir: game_dir.clone(),
        patch: Arc::clone(&patch),
    };
    let placed = tokio::task::spawn_blocking(move || place(&game_dir, &patch, &handoff))
        .await
        .map_err(|e| InjectError::Process(format!("source placement task panicked: {e}")))?;
    claim.claim();
    match placed {
        Placement::Armed(wads) => {
            info!(
                step = "prepare_sources",
                wads, "on-disk step done: the prepared game files are in place"
            );
            Ok(PatchMode::Staged)
        }
        Placement::NotReady | Placement::Abandoned => {
            Err(InjectError::Overlay(SOURCES_NOT_READY.to_owned()).into())
        }
        Placement::Unwritten(plan_at_fault) => Err(Refusal {
            error: InjectError::Overlay(SOURCES_NOT_READY.to_owned()),
            plan_at_fault,
        }),
        Placement::Refused(e) => Err(InjectError::Overlay(format!(
            "the game files this skin needs could not be prepared ({e}); the skin is refused instead of applied"
        ))
        .into()),
    }
}

fn abandoned(handoff: &StdMutex<Handoff>) -> bool {
    *lock(handoff) == Handoff::Abandoned
}

fn place(
    game_dir: &Path,
    patch: &wadalign::WadAlignPatch,
    handoff: &StdMutex<Handoff>,
) -> Placement {
    let queued = Instant::now();
    let _serial = lock(&PLACEMENT);
    let waited_ms = queued.elapsed().as_millis();
    if waited_ms >= 50 {
        info!(
            step = "prepare_sources",
            waited_ms, "An earlier placement was still finishing; this one waited for it"
        );
    }
    if abandoned(handoff) {
        return Placement::Abandoned;
    }
    let game_checked = std::cell::Cell::new(None::<Instant>);
    let game_started = std::cell::Cell::new(false);
    let stop = || {
        if game_started.get() || abandoned(handoff) {
            return true;
        }
        if game_checked
            .get()
            .is_some_and(|at| at.elapsed() < GAME_CHECK_EVERY)
        {
            return false;
        }
        game_checked.set(Some(Instant::now()));
        game_started.set(game_is_running());
        game_started.get()
    };
    let pairs = match wadalign::staging::prepare_sources(game_dir, patch, &stop) {
        Ok(pairs) => pairs,
        Err(e) => {
            error!(step = "prepare_sources", err = %e, "Game files were not prepared");
            return Placement::Unwritten(super::plan::does_not_fit(&e));
        }
    };
    if pairs.is_empty() {
        return Placement::NotReady;
    }
    if abandoned(handoff) {
        info!(
            step = "prepare_sources",
            "The patcher build was abandoned; the prepared game files are not placed"
        );
        return Placement::Abandoned;
    }
    let wads = pairs.len();
    match ltf::sources::prepare(game_dir, &pairs) {
        Ok(armed) => {
            let mut state = lock(handoff);
            if *state == Handoff::Abandoned {
                drop(state);
                undo_placement(game_dir, patch);
                return Placement::Abandoned;
            }
            *state = Handoff::Placed;
            Placement::Armed(armed)
        }
        Err(e) => {
            error!(
                step = "prepare_sources",
                wads,
                err = %e,
                "Game files were not prepared; the skin is refused instead of applied"
            );
            wadalign::staging::reset_sources(game_dir, patch);
            Placement::Refused(e)
        }
    }
}

fn undo_placement(game_dir: &Path, patch: &wadalign::WadAlignPatch) {
    let restored = ltf::sources::recover_pending();
    warn!(
        step = "prepare_sources",
        restored,
        "The patcher build was abandoned after its game files were placed; the originals were put back"
    );
    if game_is_running() {
        info!("The game is running; the prepared copies are cleaned before the next arm");
        return;
    }
    let reverted = wadalign::staging::reset_sources(game_dir, patch);
    info!(
        wads = reverted,
        "Prepared game files are clean again and ready for the next match"
    );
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
    let restore = !guard.fully_restored;
    let dir = game_dir.to_path_buf();
    let patch_bg = Arc::clone(patch);
    match tokio::task::spawn_blocking(move || {
        let _serial = lock(&PLACEMENT);
        let restored = restore.then(ltf::sources::recover_pending);
        (restored, wadalign::staging::reset_sources(&dir, &patch_bg))
    })
    .await
    {
        Ok((restored, reverted)) => {
            if let Some(n) = restored {
                guard.fully_restored = true;
                info!(
                    restored = n,
                    waited_ms, "Original game files put back after the match"
                );
            }
            info!(
                wads = reverted,
                "Prepared game files are clean again and ready for the next match"
            );
        }
        Err(e) => warn!(
            err = %e,
            "Restore task panicked; the originals stay for the next startup"
        ),
    }
}

pub(super) mod uninstall;

#[cfg(test)]
mod tests;
