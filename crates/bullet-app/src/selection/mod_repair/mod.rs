use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use bullet_inject::mod_compat::{COMPAT_REVISION, Repairer, game_hash_set, mod_hashes, mod_wads};
use bullet_inject::overlay_builder::get_or_index_game;
use bullet_platform::fs::{atomic_write, get_disk_free_space, safe_extract_zip};
use bullet_platform::game_version::game_exe;
use serde::{Deserialize, Serialize};
use tracing::{debug, info, warn};

use super::mods_store::{CUSTOM_MOD_LIMITS, STAGING_HEADROOM, unpack_modpkg, unpacked_size};

const VERDICTS_FILE: &str = "mod_repair.json";

const ORIGINALS_DIR: &str = "mod_originals";

const WORK_DIR: &str = "mod_repair_work";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Verdict {
    Compatible,
    Repaired,
    RepairedOnEachInjection,
    Incompatible,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Verdicts {
    game: String,
    #[serde(default)]
    revision: u32,
    mods: BTreeMap<String, (String, Verdict)>,
    #[serde(default)]
    kept_original: BTreeMap<String, String>,
    #[serde(default)]
    written: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScanSummary {
    pub repaired: usize,
    pub refused: usize,
}

#[derive(Debug, Clone, Default)]
pub struct CustomModsNotice(std::sync::Arc<std::sync::Mutex<Option<ScanSummary>>>);

impl CustomModsNotice {
    pub fn set(&self, summary: ScanSummary) {
        if let Ok(mut slot) = self.0.lock() {
            *slot = Some(summary);
        }
    }

    #[must_use]
    pub fn summary(&self) -> Option<ScanSummary> {
        self.0.lock().ok().and_then(|slot| *slot)
    }
}

impl RepairReport {
    #[must_use]
    pub fn this_run(&self) -> ScanSummary {
        ScanSummary {
            repaired: self.repaired.len(),
            refused: self.incompatible.len(),
        }
    }
}

static SCANNING: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

struct ScanGuard(PathBuf);

impl ScanGuard {
    fn try_enter(state_dir: &Path) -> Option<Self> {
        let mut busy = SCANNING
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if busy.iter().any(|dir| dir == state_dir) {
            return None;
        }
        busy.push(state_dir.to_path_buf());
        Some(Self(state_dir.to_path_buf()))
    }
}

impl Drop for ScanGuard {
    fn drop(&mut self) {
        let mut busy = SCANNING
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        busy.retain(|dir| *dir != self.0);
    }
}

fn totals(verdicts: &Verdicts) -> ScanSummary {
    let mut summary = ScanSummary {
        repaired: 0,
        refused: 0,
    };
    for (_, verdict) in verdicts.mods.values() {
        match verdict {
            Verdict::Repaired | Verdict::RepairedOnEachInjection => summary.repaired += 1,
            Verdict::Incompatible => summary.refused += 1,
            Verdict::Compatible => {}
        }
    }
    summary
}

#[derive(Debug, Default)]
pub struct RepairReport {
    pub checked: usize,
    pub unchanged_since_last_run: usize,
    pub kept_original: usize,
    pub repaired: Vec<PathBuf>,
    pub incompatible: Vec<PathBuf>,
    pub ran: bool,
    pub interrupted: bool,
    pub scan_running: bool,
    pub totals: Option<ScanSummary>,
}

pub fn repair_custom_mods(
    roots: &[PathBuf],
    game_dir: &Path,
    state_dir: &Path,
    cancelled: &dyn Fn() -> bool,
) -> RepairReport {
    let mut report = RepairReport::default();
    let Some(_guard) = ScanGuard::try_enter(state_dir) else {
        debug!("Custom mods are already being checked or restored; this check is skipped");
        report.scan_running = true;
        return report;
    };
    let Some(exe_stamp) = stamp(&game_exe(game_dir)) else {
        warn!(game_dir = %game_dir.display(), "Custom mods not checked at startup: the game executable was not found");
        return report;
    };
    let mut root_mods = Vec::with_capacity(roots.len());
    let mut total_mods = 0usize;
    for root in roots {
        let mut mods = Vec::new();
        collect_mods(root, &mut mods);
        total_mods += mods.len();
        root_mods.push((root, mods));
    }
    if total_mods == 0 {
        debug!("No custom mods found; skipping game WAD indexing at startup");
        return report;
    }
    let game = match get_or_index_game(game_dir) {
        Ok(game) => game,
        Err(e) => {
            warn!(error = %e, "Custom mods not checked at startup: the game could not be indexed");
            return report;
        }
    };
    let hashes = game_hash_set(&game);
    let game_stamp = format!("{exe_stamp}|{}:{}", game.len(), hashes.len());

    let verdicts_path = state_dir.join(VERDICTS_FILE);
    let mut verdicts = load_verdicts(&verdicts_path);
    if verdicts.game != game_stamp || verdicts.revision != COMPAT_REVISION {
        verdicts = Verdicts {
            game: game_stamp,
            revision: COMPAT_REVISION,
            mods: BTreeMap::new(),
            kept_original: std::mem::take(&mut verdicts.kept_original),
            written: std::mem::take(&mut verdicts.written),
        };
    }

    let started = std::time::Instant::now();
    let mut seen = Vec::new();
    let mut unstamped = 0usize;
    let mut first_unstamped: Option<String> = None;
    let mut repairer = Repairer::new(&game, &hashes);
    for (root, mods) in root_mods {
        let cx = Context {
            root,
            state: state_dir,
            originals: state_dir.join(ORIGINALS_DIR),
            work: state_dir.join(WORK_DIR),
        };
        for (path, package) in mods {
            if cancelled() {
                report.interrupted = true;
                break;
            }
            let key = path.display().to_string();
            seen.push(key.clone());
            let Some(before) = package_stamp(&path, package) else {
                unstamped += 1;
                first_unstamped.get_or_insert_with(|| key.clone());
                continue;
            };
            if verdicts.kept_original.get(&key) == Some(&before) {
                report.kept_original += 1;
                continue;
            }
            verdicts.kept_original.remove(&key);
            if verdicts.mods.get(&key).is_some_and(|(s, _)| *s == before) {
                report.unchanged_since_last_run += 1;
                continue;
            }
            report.checked += 1;
            let ours = verdicts.written.get(&key) == Some(&before);
            let outcome = repair_one(&path, package, &cx, &mut repairer, ours);
            let after = package_stamp(&path, package);
            let verdict = match outcome {
                Ok(verdict) => verdict,
                Err(reason) => {
                    warn!(mod_path = %path.display(), reason = %reason, "Custom mod could not be checked against the installed patch; it is checked again next start");
                    if let Some(after) = after.filter(|after| *after != before) {
                        verdicts.written.insert(key, after);
                    }
                    continue;
                }
            };
            match verdict {
                Verdict::Repaired => report.repaired.push(path.clone()),
                Verdict::Incompatible => report.incompatible.push(path.clone()),
                Verdict::Compatible | Verdict::RepairedOnEachInjection => {}
            }
            if let Some(after) = after {
                match verdict {
                    Verdict::Repaired => {
                        verdicts.written.insert(key.clone(), after.clone());
                    }
                    Verdict::Compatible => {
                        verdicts.written.remove(&key);
                    }
                    Verdict::Incompatible | Verdict::RepairedOnEachInjection => {}
                }
                verdicts.mods.insert(key, (after, verdict));
            }
            if verdict == Verdict::Repaired {
                save_verdicts(&verdicts_path, &verdicts);
            }
        }
        if cx.work.exists() {
            let _ = std::fs::remove_dir_all(&cx.work); // ignore-ok: scratch extraction, recreated on the next run
        }
    }
    if !report.interrupted {
        verdicts.mods.retain(|k, _| seen.contains(k));
        verdicts.kept_original.retain(|k, _| seen.contains(k));
    }

    if let Some(first) = first_unstamped {
        warn!(
            unstamped,
            first_mod = first,
            "Custom mods whose files could not be read were not checked against the installed patch"
        );
    }
    save_verdicts(&verdicts_path, &verdicts);
    report.ran = true;
    report.totals = Some(totals(&verdicts));
    info!(
        kept_original = report.kept_original,
        interrupted = report.interrupted,
        checked = report.checked,
        unchanged = report.unchanged_since_last_run,
        repaired = report.repaired.len(),
        incompatible = report.incompatible.len(),
        elapsed_ms = started.elapsed().as_millis(),
        "Custom mods checked against the installed patch"
    );
    report
}

mod files;
mod imports;
mod repair_one;
mod restore;

use files::{
    Package, child_ci, collect_mods, copy_to_originals, copy_tree, files_in, load_verdicts,
    package_stamp, save_verdicts, stamp, zip_tree,
};
pub use imports::{ImportChecks, note_import};
use repair_one::{Context, backups_in, put_back, repair_one};
pub use restore::{RestoreOutcome, forget_verdicts, restore_originals};

#[cfg(test)]
mod tests;

#[cfg(test)]
mod restore_tests;

#[cfg(test)]
mod edge_tests;
