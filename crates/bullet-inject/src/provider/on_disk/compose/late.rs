use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use tracing::info;

use super::super::plan::{Fresh, plan_now};
use crate::build::wadalign::{SlotKeys, kept};
use crate::error::InjectError;

pub const LATE_MOD: &str = "bullet_loading_name";

const POLL: Duration = Duration::from_millis(25);

static RUNNING: Mutex<Option<Job>> = Mutex::new(None);

pub(super) type Outcome = Result<(Fresh, usize), InjectError>;

pub(super) struct Job {
    pub(super) key: kept::PlanKey,
    pub(super) stop: Arc<AtomicBool>,
    pub(super) done: Receiver<Outcome>,
}

pub(super) fn may_be_late(group: &[String]) -> bool {
    matches!(group, [only] if only == LATE_MOD)
}

fn swap(job: Option<Job>) -> Option<Job> {
    let mut running = RUNNING.lock().unwrap_or_else(PoisonError::into_inner);
    std::mem::replace(&mut *running, job)
}

pub(super) fn leave_running(job: Job) {
    drop(swap(Some(job)));
}

pub(in super::super) fn stop() {
    drop(swap(None));
}

pub(super) fn start(
    game_dir: &Path,
    mods_dir: &Path,
    group: &[String],
    key: kept::PlanKey,
) -> Result<Job, InjectError> {
    if let Some(job) = swap(None).filter(|job| job.key == key) {
        return Ok(job);
    }
    let (send, done) = channel();
    let stop = Arc::new(AtomicBool::new(false));
    let (game_dir, mods_dir) = (game_dir.to_path_buf(), mods_dir.to_path_buf());
    let (group, stopped) = (group.to_vec(), Arc::clone(&stop));
    std::thread::Builder::new()
        .name("loading-name-plan".to_owned())
        .spawn(move || {
            let free = SlotKeys::new();
            let planned = plan_now(&game_dir, &mods_dir, &group, Some(key), &free, &stopped);
            let _ = send.send(planned); // ignore-ok: nobody waits for a plan that was given up
        })?;
    Ok(Job { key, stop, done })
}

impl Drop for Job {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Job {
    pub(super) fn wait(self, patience: Duration, cancel: &AtomicBool) -> Option<Outcome> {
        let started = Instant::now();
        loop {
            match self.done.recv_timeout(POLL) {
                Ok(outcome) => return Some(outcome),
                Err(RecvTimeoutError::Disconnected) => {
                    return Some(Err(InjectError::Process(
                        "the loading-screen name plan ended without a result".to_owned(),
                    )));
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
            if cancel.load(Ordering::Relaxed) {
                leave_running(self);
                return Some(Err(InjectError::Cancelled));
            }
            if started.elapsed() >= patience {
                info!(
                    waited_ms = started.elapsed().as_millis(),
                    "The skin name for the loading screen was not ready in time; the skins apply without it"
                );
                leave_running(self);
                return None;
            }
        }
    }
}
