use std::path::{Path, PathBuf};
use std::process::ExitStatus;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::StagedSetup;
use crate::update_check::Version;

const HANDOFF_FILE: &str = "handoff.json";
const SETUP_START_MARK: &str = "Bullet: setup ";
const SETUP_RAN_EXIT_CODES: std::ops::RangeInclusive<i32> = 2..=8;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Handoff {
    pub from: String,
    pub to: String,
    pub setup_log: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Installed,
    NotInstalled,
    Unexpected,
}

#[must_use]
pub fn outcome(handoff: &Handoff, running: Version) -> Outcome {
    if Version::parse(&handoff.to) == Some(running) {
        Outcome::Installed
    } else if Version::parse(&handoff.from) == Some(running) {
        Outcome::NotInstalled
    } else {
        Outcome::Unexpected
    }
}

#[must_use]
pub fn marker_path(setup: &Path) -> Option<PathBuf> {
    setup.parent().map(|dir| dir.join(HANDOFF_FILE))
}

pub fn record(setup: &Path, handoff: &Handoff) -> Result<PathBuf, String> {
    let marker =
        marker_path(setup).ok_or_else(|| format!("{} has no parent folder", setup.display()))?;
    let bytes = serde_json::to_vec(handoff).map_err(|e| e.to_string())?;
    bullet_platform::fs::atomic_write(&marker, &bytes, true)
        .map_err(|e| format!("{}: {e}", marker.display()))?;
    Ok(marker)
}

#[must_use]
pub fn installer_args(install_dir: Option<&Path>, setup_log: Option<&Path>) -> Vec<String> {
    let mut args = Vec::new();
    if let Some(dir) = install_dir {
        args.push(format!("/DIR=\"{}\"", dir.display()));
    }
    if let Some(log) = setup_log {
        args.push(format!("/LOG=\"{}\"", log.display()));
    }
    args
}

pub fn prepare_setup_log(logs_dir: &Path, version: Version) -> Result<PathBuf, String> {
    let log = logs_dir.join(format!("setup-{version}.log"));
    std::fs::create_dir_all(logs_dir).map_err(|e| format!("{}: {e}", logs_dir.display()))?;
    std::fs::File::create(&log).map_err(|e| format!("{}: {e}", log.display()))?;
    Ok(log)
}

#[must_use]
pub fn installer_failed(result: &std::io::Result<std::process::ExitStatus>) -> bool {
    !matches!(result, Ok(status) if status.success())
}

#[must_use]
pub fn setup_started(log: &str) -> bool {
    log.lines()
        .any(|line| line.contains(SETUP_START_MARK) && line.contains(" starting;"))
}

#[must_use]
pub fn log_shows_setup_start(log: &Path) -> Option<bool> {
    std::fs::read(log)
        .ok()
        .map(|bytes| setup_started(&String::from_utf8_lossy(&bytes)))
}

#[derive(Debug)]
pub enum SetupWait {
    Exited(std::io::Result<ExitStatus>),
    TookOver,
    TimedOut,
}

pub struct WaitClock<E: FnMut() -> Duration> {
    pub poll: Duration,
    pub limit: Duration,
    pub elapsed: E,
}

pub fn wait_for_setup(
    mut exited: impl FnMut() -> std::io::Result<Option<ExitStatus>>,
    mut started: impl FnMut() -> bool,
    mut clock: WaitClock<impl FnMut() -> Duration>,
) -> SetupWait {
    loop {
        match exited() {
            Ok(Some(status)) => return SetupWait::Exited(Ok(status)),
            Err(e) => return SetupWait::Exited(Err(e)),
            Ok(None) => {}
        }
        if started() {
            return SetupWait::TookOver;
        }
        if (clock.elapsed)() >= clock.limit {
            return SetupWait::TimedOut;
        }
        std::thread::sleep(clock.poll);
    }
}

#[must_use]
pub fn parent_relaunches(wait: &SetupWait, setup_started: Option<bool>) -> bool {
    match wait {
        SetupWait::TookOver | SetupWait::TimedOut => false,
        SetupWait::Exited(Err(_)) => true,
        SetupWait::Exited(Ok(status)) if status.success() => false,
        SetupWait::Exited(Ok(status)) => match setup_started {
            Some(started) => !started,
            None => !status
                .code()
                .is_some_and(|code| SETUP_RAN_EXIT_CODES.contains(&code)),
        },
    }
}

pub fn begin(setup: &StagedSetup, setup_log: &str) -> Result<PathBuf, String> {
    let from = Version::current().map_or_else(
        || env!("CARGO_PKG_VERSION").to_owned(),
        |version| version.to_string(),
    );
    let handoff = Handoff {
        from,
        to: setup.version.to_string(),
        setup_log: setup_log.to_owned(),
    };
    record(&setup.path, &handoff)
}

pub fn report(staging_dir: &Path) {
    let marker = staging_dir.join(HANDOFF_FILE);
    let bytes = match std::fs::read(&marker) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
        Err(e) => {
            tracing::warn!(path = %marker.display(), error = %e, "The previous update handoff could not be read; its outcome is unknown");
            return;
        }
    };
    let handoff: Handoff = match serde_json::from_slice(&bytes) {
        Ok(handoff) => handoff,
        Err(e) => {
            tracing::warn!(path = %marker.display(), error = %e, "The previous update handoff is unreadable; its outcome is unknown");
            return;
        }
    };
    let Some(running) = Version::current() else {
        return;
    };
    let Handoff {
        from,
        to,
        setup_log,
    } = &handoff;
    let setup_ran = log_shows_setup_start(Path::new(setup_log));
    match outcome(&handoff, running) {
        Outcome::Installed => {
            tracing::info!(
                from,
                to,
                setup_log,
                "Bullet was reopened by the updater on the new version"
            );
        }
        Outcome::NotInstalled => {
            tracing::warn!(
                from,
                to,
                setup_log,
                setup_ran = ?setup_ran,
                "The last update did not install; Bullet still runs the previous version"
            );
        }
        Outcome::Unexpected => {
            tracing::warn!(from, to, running = %running, setup_log, setup_ran = ?setup_ran, "Bullet runs a version the last update did not install");
        }
    }
}
