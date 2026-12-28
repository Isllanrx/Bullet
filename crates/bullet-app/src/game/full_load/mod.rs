pub mod plan;
pub mod policy;
pub mod reader;
pub mod recent;
mod session;

#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use bullet_platform::tray::TrayController;
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, warn};

use policy::Notice;

const LEAGUE_PROCESSES: [&str; 3] = [
    "League of Legends.exe",
    "LeagueClient.exe",
    "LeagueClientUx.exe",
];

static GATE: OnceLock<watch::Sender<bool>> = OnceLock::new();
const COVERAGE_LASTS: Duration = Duration::from_secs(20 * 60);

static COVERED: OnceLock<Mutex<Coverage>> = OnceLock::new();
static TRAY: Mutex<Option<TrayController>> = Mutex::new(None);
static PENDING: Mutex<Vec<Notice>> = Mutex::new(Vec::new());

fn gate() -> &'static watch::Sender<bool> {
    GATE.get_or_init(|| watch::channel(true).0)
}

pub(crate) struct GateGuard(());

impl GateGuard {
    pub(crate) fn close() -> Self {
        gate().send_replace(false);
        Self(())
    }
}

impl Drop for GateGuard {
    fn drop(&mut self) {
        gate().send_replace(true);
    }
}

#[must_use]
pub fn is_closed() -> bool {
    !*gate().borrow()
}

pub async fn wait_open(token: &CancellationToken) {
    let mut open = gate().subscribe();
    tokio::select! {
        () = token.cancelled() => {}
        waited = open.wait_for(|open| *open) => {
            if waited.is_err() {
                debug!("The full loading gate is gone; Bullet carries on");
            }
        }
    }
}

#[derive(Default)]
struct Coverage(HashMap<String, (u64, Instant)>);

impl Coverage {
    fn mark(&mut self, path: &Path, size: u64, now: Instant) {
        self.0.insert(covered_key(path), (size, now));
    }

    fn covers(&self, path: &Path, size: u64, now: Instant) -> bool {
        self.0
            .get(&covered_key(path))
            .is_some_and(|(bytes, at)| *bytes == size && now.duration_since(*at) < COVERAGE_LASTS)
    }
}

fn covered_paths() -> &'static Mutex<Coverage> {
    COVERED.get_or_init(|| Mutex::new(Coverage::default()))
}

fn covered_key(path: &Path) -> String {
    path.to_string_lossy()
        .replace('/', "\\")
        .to_ascii_lowercase()
}

pub(crate) fn mark_covered(paths: impl IntoIterator<Item = (PathBuf, u64)>) {
    let mut covered = covered_paths()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let now = Instant::now();
    for (path, size) in paths {
        covered.mark(&path, size, now);
    }
}

pub fn forget_covered() {
    covered_paths()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .0
        .clear();
}

#[must_use]
pub fn covered(path: &Path, size: u64) -> bool {
    covered_paths()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .covers(path, size, Instant::now())
}

fn league_running() -> bool {
    league_seen(bullet_platform::process::ProcessFinder::find_any_process(
        &LEAGUE_PROCESSES,
    ))
}

fn league_seen<T, E: std::fmt::Display>(found: Result<Option<T>, E>) -> bool {
    match found {
        Ok(found) => found.is_some(),
        Err(e) => {
            warn!(error = %e, "Process list unavailable; full loading treats League as running and stops");
            true
        }
    }
}

pub fn attach_tray(tray: TrayController) {
    let pending: Vec<Notice> = std::mem::take(
        &mut *PENDING
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
    );
    for notice in pending {
        show_notice(&tray, notice);
    }
    *TRAY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(tray);
}

fn deliver(notice: Notice) {
    let tray = TRAY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    match tray {
        Some(tray) => show_notice(&tray, notice),
        None => PENDING
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(notice),
    }
}

#[must_use]
pub fn notice_body(text: &bullet_platform::i18n::Text, notice: Notice) -> &'static str {
    match notice {
        Notice::LeagueOpened => text.full_loading_aborted_body,
        Notice::LeagueOpen => text.full_loading_skipped_league_open,
        Notice::Memory => text.full_loading_skipped_memory,
        Notice::Skipped => text.full_loading_cancelled_body,
    }
}

fn show_notice(tray: &TrayController, notice: Notice) {
    let text = bullet_platform::i18n::text();
    tray.notify(text.full_loading_title, notice_body(text, notice));
}

pub fn record_play(state_dir: &Path, state: &bullet_core::state::AppState) {
    let map_id = state.queue.as_ref().map(|queue| queue.map_id);
    let champion = state
        .champion_id
        .map(bullet_classic::builder::normalize_champion_id);
    let mut recent = recent::load(state_dir);
    if recent.record(map_id, champion) {
        recent::save(state_dir, &recent);
    }
}

const LEAGUE_CLOSE_POLL: Duration = Duration::from_secs(2);

pub fn start(
    supervisor: &mut bullet_core::supervisor::Supervisor,
    game_dir: &Path,
    state_dir: &Path,
    state: &bullet_core::state::StateReceiver,
) {
    let guard = GateGuard::close();
    let state = state.clone();
    let game_dir = game_dir.to_path_buf();
    let state_dir = state_dir.to_path_buf();
    supervisor.spawn_oneshot("full-load", move |token| async move {
        if wait_until_league_is_closed(&token).await {
            session::run(game_dir.clone(), state_dir, token.clone(), guard).await;
            seed_sources(&game_dir).await;
            if crate::client_opening::wait_opened(&token, &state).await {
                learn_sources(&game_dir).await;
            }
        } else {
            drop(guard);
        }
    });
}

async fn seed_sources(game_dir: &Path) {
    let guard = GateGuard::close();
    let dir = game_dir.to_path_buf();
    let seeded = tokio::task::spawn_blocking(move || {
        bullet_inject::wadalign::staging::warm_shared_sources(&dir)
    })
    .await;
    drop(guard);
    match seeded {
        Ok(0) => {}
        Ok(wads) => info!(wads, "The shared game archives are prepared"),
        Err(e) => {
            warn!(error = %e, "The file preparation task panicked; the next match refuses the skin")
        }
    }
}

async fn learn_sources(game_dir: &Path) {
    let dir = game_dir.to_path_buf();
    let learned = tokio::task::spawn_blocking(move || {
        bullet_inject::wadalign::staging::learn_shared_sources(&dir)
    })
    .await;
    match learned {
        Ok(0) => {}
        Ok(wads) => info!(
            wads,
            "The original game archives were read ahead of the next arm"
        ),
        Err(e) => {
            warn!(error = %e, "The read-ahead of the original game archives panicked; the next arm reads them itself")
        }
    }
}

async fn wait_until_league_is_closed(token: &CancellationToken) -> bool {
    if !league_running() {
        return true;
    }
    info!(
        "League of Legends is already open; Bullet arms nothing and full loading waits for it to close"
    );
    deliver(Notice::LeagueOpen);
    let waiting_since = Instant::now();
    loop {
        tokio::select! {
            () = token.cancelled() => return false,
            () = tokio::time::sleep(LEAGUE_CLOSE_POLL) => {}
        }
        if !league_running() {
            info!(
                waited_ms = u64::try_from(waiting_since.elapsed().as_millis()).unwrap_or(u64::MAX),
                "League of Legends closed; full loading starts now"
            );
            return true;
        }
    }
}
