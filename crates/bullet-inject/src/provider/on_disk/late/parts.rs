use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use tracing::{info, warn};

use super::super::compose;
use super::super::plan::{Planned, plan_or_load};
use super::{ARM_NEEDS, POLL};
use crate::error::InjectError;

struct StopOnDrop(Arc<AtomicBool>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

pub(super) struct Skins {
    pub(super) planned: Planned,
    pub(super) whole: bool,
}

impl Skins {
    fn whole(planned: Planned) -> Self {
        Self {
            planned,
            whole: true,
        }
    }
}

fn wait_for<T>(answer: &Receiver<T>, limit: Duration, cancel: &AtomicBool) -> Option<T> {
    if limit.is_zero() {
        return None;
    }
    let started = Instant::now();
    loop {
        match answer.recv_timeout(POLL) {
            Ok(done) => return Some(done),
            Err(RecvTimeoutError::Disconnected) => return None,
            Err(RecvTimeoutError::Timeout) => {}
        }
        if cancel.load(Ordering::Relaxed) || started.elapsed() >= limit {
            return None;
        }
    }
}

pub(super) fn plan_before(
    game_by: Option<Instant>,
    store: Option<&Path>,
    game_dir: &Path,
    mods_dir: &Path,
    mods: &[String],
    cancel: &AtomicBool,
) -> Result<Skins, InjectError> {
    let split = game_by.zip(store).and_then(|(by, dir)| {
        Some((
            by,
            dir,
            compose::split_unplanned(dir, game_dir, mods_dir, mods, cancel)?,
        ))
    });
    let Some((game_by, dir, (main, others))) = split else {
        return plan_or_load(store, game_dir, mods_dir, mods, cancel).map(Skins::whole);
    };
    let stop = Arc::new(AtomicBool::new(false));
    let _stopping = StopOnDrop(Arc::clone(&stop));
    let (main_kept, main_is_kept) = channel::<()>();
    let (send, answer) = channel();
    let (folder, game, mods_root) = (
        dir.to_path_buf(),
        game_dir.to_path_buf(),
        mods_dir.to_path_buf(),
    );
    let (all, rest) = (mods.to_vec(), others.clone());
    std::thread::Builder::new()
        .name("other-mods".to_owned())
        .spawn(move || {
            if let Ok(planned) = plan_or_load(Some(&folder), &game, &mods_root, &rest, &stop) {
                planned.origin.keep_now(Some(&folder));
            }
            if main_is_kept.recv().is_ok() {
                let _ = send.send(plan_or_load(Some(&folder), &game, &mods_root, &all, &stop)); // ignore-ok: the arm went on without the other mods
            }
        })?;
    let first = plan_or_load(store, game_dir, mods_dir, &main, cancel)?;
    first.origin.keep_now(store);
    let _ = main_kept.send(()); // ignore-ok: the thread ended early and the wait below sees it
    let limit = game_by
        .saturating_duration_since(Instant::now())
        .saturating_sub(ARM_NEEDS);
    let started = Instant::now();
    match wait_for(&answer, limit, cancel) {
        Some(Ok(planned)) => return Ok(Skins::whole(planned)),
        Some(Err(error)) => {
            warn!(mods = ?others, %error, "The other mods could not be planned; the skin applies without them");
        }
        None if cancel.load(Ordering::Relaxed) => return Err(InjectError::Cancelled),
        None => info!(
            mods = ?others,
            waited_ms = started.elapsed().as_millis(),
            "The game is about to start; the skin applies without the other mods, which were not ready"
        ),
    }
    Ok(Skins {
        planned: first,
        whole: false,
    })
}
