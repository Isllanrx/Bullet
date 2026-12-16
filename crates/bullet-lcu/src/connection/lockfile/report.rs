use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use tracing::{debug, info};

const MAX_PROBLEMS: usize = 64;

static PROBLEMS: Mutex<ProblemSet> = Mutex::new(ProblemSet::new());
static SEEN: Mutex<Seen> = Mutex::new(Seen {
    located: None,
    client: None,
    missing: false,
});

struct ProblemSet {
    reported: BTreeSet<String>,
}

impl ProblemSet {
    const fn new() -> Self {
        Self {
            reported: BTreeSet::new(),
        }
    }

    fn first(&mut self, key: &str) -> bool {
        if self.reported.contains(key) || self.reported.len() >= MAX_PROBLEMS {
            return false;
        }
        self.reported.insert(key.to_owned())
    }
}

struct Seen {
    located: Option<PathBuf>,
    client: Option<(u32, u16)>,
    missing: bool,
}

#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct Scan {
    pub(crate) seen_dir_checked: bool,
    pub(crate) installs_checked: usize,
    pub(crate) procs_scanned: usize,
    pub(crate) rejected_not_client: usize,
    pub(crate) rejected_unreadable: usize,
    pub(crate) stale: usize,
    pub(crate) ux_seen: usize,
    pub(crate) ux_unreadable: usize,
    pub(crate) ux_without_credentials: usize,
}

fn seen() -> MutexGuard<'static, Seen> {
    SEEN.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn first_report(key: &str) -> bool {
    PROBLEMS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .first(key)
}

pub(crate) fn found() {
    PROBLEMS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .reported
        .clear();
    seen().missing = false;
}

pub(crate) fn located(path: &Path, source: &str) {
    let changed = {
        let mut seen = seen();
        let changed = seen.located.as_deref() != Some(path);
        if changed {
            seen.located = Some(path.to_path_buf());
        }
        changed
    };
    if changed {
        info!(path = %path.display(), source, "Lockfile located");
    } else {
        debug!(path = %path.display(), source, "Lockfile located");
    }
}

pub(crate) fn client_changed(pid: u32, port: u16) -> bool {
    let mut seen = seen();
    let changed = seen.client != Some((pid, port));
    seen.client = Some((pid, port));
    changed
}

pub(crate) fn missing(scan: &Scan, elapsed_ms: u64) {
    let first = {
        let mut seen = seen();
        let first = !seen.missing;
        seen.missing = true;
        seen.located = None;
        seen.client = None;
        first
    };
    macro_rules! missing_line {
        ($level:ident) => {
            $level!(
                seen_dir_checked = scan.seen_dir_checked,
                installs_checked = scan.installs_checked,
                procs_scanned = scan.procs_scanned,
                rejected_not_client = scan.rejected_not_client,
                rejected_unreadable = scan.rejected_unreadable,
                stale = scan.stale,
                ux_seen = scan.ux_seen,
                ux_unreadable = scan.ux_unreadable,
                ux_without_credentials = scan.ux_without_credentials,
                elapsed_ms,
                "League Client lockfile not found"
            )
        };
    }
    if first {
        missing_line!(info);
    } else {
        missing_line!(debug);
    }
}

macro_rules! warn_once {
    ($key:expr, $($arg:tt)+) => {
        if crate::lockfile::report::first_report($key) {
            ::tracing::warn!($($arg)+)
        } else {
            ::tracing::debug!($($arg)+)
        }
    };
}
pub(crate) use warn_once;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_problem_that_flips_back_is_not_reported_again() {
        let mut problems = ProblemSet::new();
        assert!(problems.first("a"));
        assert!(problems.first("b"));
        assert!(!problems.first("a"));
        assert!(!problems.first("b"));
    }

    #[test]
    fn the_problem_set_stops_growing_at_its_cap() {
        let mut problems = ProblemSet::new();
        for index in 0..MAX_PROBLEMS {
            assert!(problems.first(&index.to_string()));
        }
        assert!(!problems.first("one too many"));
        assert_eq!(problems.reported.len(), MAX_PROBLEMS);
    }
}
