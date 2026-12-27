mod parts;

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use tracing::{info, warn};

use super::compose;
use super::plan::{Planned, current_key, plan_now, plan_or_load};
use crate::build::wadalign::{SlotKeys, WadAlignPatch, kept};
use crate::error::InjectError;
use crate::mod_compat::mod_files;

pub const LATE_MOD: &str = "bullet_loading_name";

const POLL: Duration = Duration::from_millis(25);

const ARM_NEEDS: Duration = Duration::from_secs(2);
const KNOWN_START_PATIENCE: Duration = Duration::from_secs(8);

static CURRENT: Mutex<Option<Arc<Job>>> = Mutex::new(None);
static GAME_BY: Mutex<Option<Instant>> = Mutex::new(None);

pub fn expect_game_by(moment: Option<Instant>) {
    *GAME_BY.lock().unwrap_or_else(PoisonError::into_inner) = moment;
}

pub(super) fn time_for_the_name(
    patience: Duration,
    game_by: Option<Instant>,
    now: Instant,
    planning: Duration,
) -> Option<Duration> {
    let Some(game_by) = game_by else {
        return Some(patience);
    };
    let spare = game_by
        .saturating_duration_since(now)
        .checked_sub(ARM_NEEDS + planning)?;
    let extended = KNOWN_START_PATIENCE.min(spare.saturating_sub(ARM_NEEDS));
    Some(patience.min(spare).max(extended))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Name {
    Ready,
    Missing,
    Interrupted,
}

#[derive(Default)]
pub(super) struct Job {
    key: Option<kept::PlanKey>,
    stop: AtomicBool,
    ready: Mutex<Option<bool>>,
    ended: Condvar,
}

struct EndOnDrop(Arc<Job>);

impl Drop for EndOnDrop {
    fn drop(&mut self) {
        self.0.end(false);
    }
}

impl Job {
    pub(super) fn of(key: Option<kept::PlanKey>) -> Arc<Self> {
        Arc::new(Self {
            key,
            ..Self::default()
        })
    }

    pub(super) fn end(&self, ready: bool) {
        let mut state = self.ready.lock().unwrap_or_else(PoisonError::into_inner);
        state.get_or_insert(ready);
        self.ended.notify_all();
    }

    pub(super) fn wait(&self, patience: Duration, interrupted: &dyn Fn() -> bool) -> Name {
        let started = Instant::now();
        let mut state = self.ready.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            match *state {
                Some(true) => return Name::Ready,
                Some(false) => return Name::Missing,
                None if interrupted() => return Name::Interrupted,
                None if started.elapsed() >= patience => {
                    info!(
                        waited_ms = started.elapsed().as_millis(),
                        "The skin name for the loading screen was not ready in time; the skins apply without it"
                    );
                    return Name::Missing;
                }
                None => {}
            }
            state = self
                .ended
                .wait_timeout(state, POLL)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
}

fn replace(current: &mut Option<Arc<Job>>, job: Arc<Job>) {
    if let Some(older) = current.replace(job) {
        older.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
pub(super) fn run(job: Arc<Job>) {
    replace(
        &mut CURRENT.lock().unwrap_or_else(PoisonError::into_inner),
        job,
    );
}

pub(super) fn stop() {
    let mut current = CURRENT.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(job) = current.take() {
        job.stop.store(true, Ordering::Relaxed);
    }
}

pub(super) fn without_name(mods: &[String]) -> Option<Vec<String>> {
    let skins: Vec<String> = mods.iter().filter(|m| *m != LATE_MOD).cloned().collect();
    (!skins.is_empty() && skins.len() < mods.len()).then_some(skins)
}

fn writes_every_archive(mods_dir: &Path, patch: &WadAlignPatch) -> bool {
    let archives = mod_files(&mods_dir.join(LATE_MOD)).wads;
    !archives.is_empty()
        && archives.iter().all(|archive| {
            let name = archive.file_name();
            patch.wads.keys().any(|wad| {
                wad.file_name()
                    .zip(name)
                    .is_some_and(|(wad, name)| wad.eq_ignore_ascii_case(name))
            })
        })
}

fn prepare(game_dir: &Path, mods_dir: &Path, stop: &AtomicBool) -> bool {
    let name = [LATE_MOD.to_owned()];
    match plan_now(game_dir, mods_dir, &name, None, &SlotKeys::new(), stop) {
        Ok((plan, _)) => {
            let whole = writes_every_archive(mods_dir, &plan.patch);
            if !whole {
                info!(
                    "The skin name for the loading screen has no place in the game files; the skins apply without it"
                );
            }
            whole
        }
        Err(InjectError::Cancelled) => false,
        Err(error) => {
            warn!(%error, "The skin name for the loading screen could not be prepared; the skins apply without it");
            false
        }
    }
}

pub(super) fn start(
    game_dir: &Path,
    mods_dir: &Path,
    cancel: &AtomicBool,
) -> Result<Arc<Job>, InjectError> {
    let key = current_key(game_dir, mods_dir, &[LATE_MOD.to_owned()], cancel);
    let mut current = CURRENT.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(job) = current
        .as_ref()
        .filter(|job| key.is_some() && job.key == key)
    {
        return Ok(Arc::clone(job));
    }
    let job = Job::of(key);
    let ending = EndOnDrop(Arc::clone(&job));
    let (game_dir, mods_dir) = (game_dir.to_path_buf(), mods_dir.to_path_buf());
    std::thread::Builder::new()
        .name("loading-name".to_owned())
        .spawn(move || {
            let ready = prepare(&game_dir, &mods_dir, &ending.0.stop);
            ending.0.end(ready);
        })?;
    replace(&mut current, Arc::clone(&job));
    Ok(job)
}

pub fn prepare_name(game_dir: &Path, mods_dir: &Path) {
    if let Err(error) = start(game_dir, mods_dir, &AtomicBool::new(false)) {
        warn!(%error, "The skin name for the loading screen could not be started early; the arm starts it");
    }
}

pub(super) fn plan_in_time(
    store: Option<&Path>,
    game_dir: &Path,
    mods_dir: &Path,
    mods: &[String],
    patience: Duration,
    cancel: &AtomicBool,
) -> Result<Planned, InjectError> {
    let skins = without_name(mods)
        .filter(|_| !compose::is_planned(store, game_dir, mods_dir, mods, cancel));
    let game_by = *GAME_BY.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(skins) = skins else {
        return parts::plan_before(game_by, store, game_dir, mods_dir, mods, cancel)
            .map(|skins| skins.planned);
    };
    let job = start(game_dir, mods_dir, cancel)?;
    let planning = Instant::now();
    let planned = parts::plan_before(game_by, store, game_dir, mods_dir, &skins, cancel)?;
    let without = planned.planned;
    if !planned.whole {
        return Ok(without);
    }
    let now = Instant::now();
    let Some(patience) = time_for_the_name(patience, game_by, now, now - planning) else {
        info!("The game is about to start; the skins apply without their loading-screen name");
        return Ok(without);
    };
    match job.wait(patience, &|| cancel.load(Ordering::Relaxed)) {
        Name::Interrupted => return Err(InjectError::Cancelled),
        Name::Missing => return Ok(without),
        Name::Ready => {}
    }
    without.origin.keep_now(store);
    match plan_or_load(store, game_dir, mods_dir, mods, cancel) {
        Err(error) if !matches!(error, InjectError::Cancelled) => {
            warn!(%error, "The skins could not be planned with their loading-screen name; they apply without it");
            Ok(without)
        }
        planned => planned,
    }
}
