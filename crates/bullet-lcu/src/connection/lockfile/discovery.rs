use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Instant;

use bullet_platform::process::{ProcessEntry, ProcessFinder};
use tracing::{debug, info};

use super::Lockfile;
use super::report::{self, Scan, warn_once};
use crate::error::LcuError;

static SEEN_LOCKFILE_DIR: Mutex<Option<PathBuf>> = Mutex::new(None);

#[must_use]
pub fn seen_lockfile_dir() -> Option<PathBuf> {
    SEEN_LOCKFILE_DIR
        .lock()
        .ok()
        .and_then(|guard| guard.clone())
}

pub fn remember_lockfile_dir(lockfile_path: &Path) {
    let Some(parent) = lockfile_path.parent() else {
        return;
    };
    let mut guard = SEEN_LOCKFILE_DIR
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if guard.as_deref() == Some(parent) {
        return;
    }
    info!(
        old = %guard.as_deref().map_or_else(|| "none".into(), |p| p.display().to_string()),
        new = %parent.display(),
        "Lockfile folder changed"
    );
    *guard = Some(parent.to_path_buf());
}

fn is_client_exe_name(name: &str) -> bool {
    bullet_platform::game_version::CLIENT_EXES
        .iter()
        .any(|exe| name.eq_ignore_ascii_case(exe))
}

fn is_ux_exe_name(name: &str) -> bool {
    bullet_platform::game_version::CLIENT_EXES
        .iter()
        .any(|exe| name.eq_ignore_ascii_case(exe) && exe.to_ascii_lowercase().contains("ux"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Candidate {
    Absent,
    Unreadable,
    NotClient,
    Accepted,
}

fn classify_candidate(path: &Path, snapshot: Option<&[ProcessEntry]>) -> Candidate {
    if !path.is_file() {
        return Candidate::Absent;
    }
    let content = match std::fs::read_to_string(path) {
        Ok(content) => content,
        Err(e) => {
            debug!(path = %path.display(), error = %e, "Lockfile candidate could not be read");
            return Candidate::Unreadable;
        }
    };
    let Ok(data) = Lockfile::parse(&content) else {
        return Candidate::Accepted;
    };
    if data.pid == 0 {
        return Candidate::NotClient;
    }
    let Some(processes) = snapshot else {
        return Candidate::Accepted;
    };
    if processes
        .iter()
        .find(|p| p.pid == data.pid)
        .is_some_and(|p| is_client_exe_name(&p.name))
    {
        Candidate::Accepted
    } else {
        Candidate::NotClient
    }
}

#[cfg(test)]
pub(crate) fn is_lockfile_candidate(path: &Path, snapshot: Option<&[ProcessEntry]>) -> bool {
    classify_candidate(path, snapshot) == Candidate::Accepted
}

fn process_snapshot() -> Option<Vec<ProcessEntry>> {
    match ProcessFinder::running_processes() {
        Ok(processes) => Some(processes),
        Err(e) => {
            warn_once!(
                "process-snapshot",
                error = %e,
                "Process list unavailable; lockfile candidates are not checked against running clients"
            );
            None
        }
    }
}

fn candidate_lockfiles_in_dir(dir: &Path) -> [PathBuf; 3] {
    [
        dir.join("lockfile"),
        dir.join("LeagueClient").join("lockfile"),
        dir.join("Contents/LoL/lockfile"),
    ]
}

fn find_in_dir(
    dir: &Path,
    snapshot: Option<&[ProcessEntry]>,
    source: &str,
    scan: &mut Scan,
) -> Option<PathBuf> {
    for candidate in candidate_lockfiles_in_dir(dir) {
        match classify_candidate(&candidate, snapshot) {
            Candidate::Accepted => {
                report::located(&candidate, source);
                return Some(candidate);
            }
            Candidate::Unreadable => scan.rejected_unreadable += 1,
            Candidate::NotClient => scan.rejected_not_client += 1,
            Candidate::Absent => {}
        }
    }
    None
}

pub fn find_lockfile_path_with(
    explicit_path: Option<&Path>,
    seen_dir: Option<&Path>,
) -> Option<PathBuf> {
    find_scanned(explicit_path, seen_dir, &mut Scan::default())
}

fn find_scanned(
    explicit_path: Option<&Path>,
    seen_dir: Option<&Path>,
    scan: &mut Scan,
) -> Option<PathBuf> {
    if let Some(p) = explicit_path {
        if p.is_file() {
            report::located(p, "explicit");
            return Some(p.to_path_buf());
        }
        warn_once!(
            &format!("configured:{}", p.display()),
            path = %p.display(),
            "Configured lockfile path does not exist; falling back to discovery"
        );
    }

    match std::env::var("LCU_LOCKFILE") {
        Ok(env_val) => {
            let env_path = PathBuf::from(env_val);
            if env_path.is_file() {
                report::located(&env_path, "LCU_LOCKFILE");
                return Some(env_path);
            }
            warn_once!(
                &format!("env:{}", env_path.display()),
                path = %env_path.display(),
                "LCU_LOCKFILE is set but points nowhere"
            );
        }
        Err(std::env::VarError::NotUnicode(_)) => {
            warn_once!(
                "env:not-unicode",
                "LCU_LOCKFILE is set but is not valid Unicode; ignored"
            );
        }
        Err(std::env::VarError::NotPresent) => {}
    }

    let snapshot = process_snapshot();
    let snap_ref = snapshot.as_deref();

    if let Some(dir) = seen_dir {
        scan.seen_dir_checked = true;
        if let Some(found) = find_in_dir(dir, snap_ref, "seen-dir", scan) {
            return Some(found);
        }
    }

    for install in bullet_platform::paths::riot_league_installs() {
        scan.installs_checked += 1;
        if let Some(found) = find_in_dir(&install, snap_ref, "riot-client-installs", scan) {
            return Some(found);
        }
    }

    if let Some(processes) = snap_ref {
        for proc_entry in processes.iter().filter(|p| is_client_exe_name(&p.name)) {
            scan.procs_scanned += 1;
            match ProcessFinder::get_process_path(proc_entry.pid) {
                Ok(Some(exe_path)) => {
                    for ancestor in exe_path.ancestors().skip(1).take(7) {
                        if let Some(found) =
                            find_in_dir(ancestor, snap_ref, proc_entry.name.as_str(), scan)
                        {
                            return Some(found);
                        }
                    }
                    warn_once!(
                        &format!("beside:{}", exe_path.display()),
                        process = %proc_entry.name,
                        exe = %exe_path.display(),
                        "Client process is running but no lockfile was found beside it"
                    );
                }
                Ok(None) => {}
                Err(e) => {
                    warn_once!(
                        &format!("inspect:{}:{e}", proc_entry.name),
                        process = %proc_entry.name,
                        error = %e,
                        "Could not inspect processes while looking for the client"
                    );
                }
            }
        }
    }

    None
}

#[must_use]
pub fn lockfile_folders(explicit_path: Option<&Path>, seen_dir: Option<&Path>) -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(p) = explicit_path
        && let Some(parent) = p.parent()
    {
        candidates.push(parent.to_path_buf());
    }
    if let Ok(env_val) = std::env::var("LCU_LOCKFILE")
        && let Some(parent) = Path::new(&env_val).parent()
    {
        candidates.push(parent.to_path_buf());
    }
    if let Some(dir) = seen_dir.map(Path::to_path_buf).or_else(seen_lockfile_dir) {
        candidates.push(dir);
    }
    for install in bullet_platform::paths::riot_league_installs() {
        let macos_sub = install.join("Contents/LoL");
        candidates.push(install);
        candidates.push(macos_sub);
    }

    let mut seen_keys = HashSet::new();
    let mut folders = Vec::new();
    for folder in candidates {
        if !folder.is_dir() {
            continue;
        }
        let key = folder
            .canonicalize()
            .unwrap_or_else(|_| folder.clone())
            .to_string_lossy()
            .to_ascii_lowercase();
        if seen_keys.insert(key) {
            folders.push(folder);
        }
    }
    folders
}

pub(crate) fn discover_with_seen(
    explicit_path: Option<&Path>,
    seen_dir: Option<&Path>,
) -> Result<Lockfile, LcuError> {
    let started = Instant::now();
    let mut scan = Scan::default();
    let mut saw_lockfile = false;
    if let Some(path) = find_scanned(explicit_path, seen_dir, &mut scan) {
        saw_lockfile = true;
        remember_lockfile_dir(&path);
        if let Ok(lockfile) = Lockfile::from_file(&path) {
            if lockfile.is_client_alive() {
                report::found();
                return Ok(lockfile);
            }
            scan.stale += 1;
            warn_once!(
                &format!("stale:{}:{}", path.display(), lockfile.pid),
                path = %path.display(),
                pid = lockfile.pid,
                port = lockfile.port,
                "Stale lockfile: the client process is gone. Not connecting"
            );
        } else {
            scan.rejected_unreadable += 1;
        }
    }

    if let Some(processes) = process_snapshot() {
        for proc_entry in processes.iter().filter(|p| is_ux_exe_name(&p.name)) {
            scan.ux_seen += 1;
            let Some(cmd) = bullet_platform::process::query_process_cmdline(proc_entry.pid) else {
                scan.ux_unreadable += 1;
                continue;
            };
            let Some(found) = Lockfile::parse_ux_cmdline(&cmd, proc_entry.pid) else {
                scan.ux_without_credentials += 1;
                continue;
            };
            if report::client_changed(found.pid, found.port) {
                info!(
                    pid = found.pid,
                    port = found.port,
                    token_len = found.auth_token.len(),
                    "LCU credentials recovered from LeagueClientUx command line"
                );
            } else {
                debug!(
                    pid = found.pid,
                    port = found.port,
                    "LCU credentials recovered from LeagueClientUx command line"
                );
            }
            report::found();
            return Ok(found);
        }
        if scan.ux_seen > 0 && saw_lockfile {
            warn_once!(
                &format!(
                    "cmdline:{}:{}:{}",
                    scan.ux_seen, scan.ux_unreadable, scan.ux_without_credentials
                ),
                ux_seen = scan.ux_seen,
                unreadable = scan.ux_unreadable,
                without_credentials = scan.ux_without_credentials,
                "LeagueClientUx is running but its command line gave no LCU credentials"
            );
        }
    }
    report::missing(
        &scan,
        u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
    );
    Err(LcuError::LockfileNotFound)
}
