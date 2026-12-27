use super::*;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct RestoreOutcome {
    pub busy: bool,
    pub restored: usize,
    pub failed: Vec<String>,
}

pub fn restore_originals(roots: &[PathBuf], state_dir: &Path) -> RestoreOutcome {
    let mut outcome = RestoreOutcome::default();
    let Some(_guard) = ScanGuard::try_enter(state_dir) else {
        outcome.busy = true;
        return outcome;
    };
    let originals = state_dir.join(ORIGINALS_DIR);
    let verdicts_path = state_dir.join(VERDICTS_FILE);
    let mut verdicts = load_verdicts(&verdicts_path);
    for root in roots {
        let mut mods = Vec::new();
        collect_mods(root, &mut mods);
        for (path, package) in mods {
            let key = path.display().to_string();
            let Some(written) = verdicts.written.get(&key) else {
                continue;
            };
            if package_stamp(&path, package).as_ref() != Some(written) {
                debug!(mod_path = %path.display(), "Custom mod changed since it was repaired; its old original is not put back");
                continue;
            }
            let Ok(relative) = path.strip_prefix(root) else {
                continue;
            };
            let backups = match backups_in(&originals.join(relative)) {
                Ok(backups) => backups,
                Err(e) => {
                    outcome.failed.push(format!(
                        "could not read the backup of '{}': {e}",
                        path.display()
                    ));
                    continue;
                }
            };
            if backups.is_empty() {
                debug!(mod_path = %path.display(), "Repaired custom mod has no backup to put back");
                continue;
            }
            let (moved, failed) = put_back(root, &originals, &backups);
            let whole = failed.is_empty();
            outcome.failed.extend(failed);
            if moved == 0 {
                continue;
            }
            verdicts.mods.remove(&key);
            verdicts.written.remove(&key);
            if let Some(current) = package_stamp(&path, package) {
                if !whole {
                    verdicts.written.insert(key.clone(), current.clone());
                }
                verdicts.kept_original.insert(key, current);
            }
            outcome.restored += usize::from(whole);
        }
    }
    save_verdicts(&verdicts_path, &verdicts);
    info!(
        mods = outcome.restored,
        failed = outcome.failed.len(),
        first_failure = outcome.failed.first().map_or("-", String::as_str),
        "Custom mods restored to their original files at the user's request"
    );
    outcome
}

pub fn forget_verdicts(state_dir: &Path) -> bool {
    let path = state_dir.join(VERDICTS_FILE);
    let Some(_guard) = ScanGuard::try_enter(state_dir) else {
        return false;
    };
    if !path.exists() {
        return false;
    }
    let mut verdicts = load_verdicts(&path);
    verdicts.mods.clear();
    verdicts.kept_original.clear();
    save_verdicts(&path, &verdicts);
    true
}
