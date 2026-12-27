use super::*;

const REPLACED_DIR: &str = "mod_originals_replaced";

pub(super) struct Context<'a> {
    pub(super) root: &'a Path,
    pub(super) state: &'a Path,
    pub(super) originals: PathBuf,
    pub(super) work: PathBuf,
}

pub(super) fn backups_in(backup: &Path) -> std::io::Result<Vec<PathBuf>> {
    if backup.is_dir() {
        files_in(backup)
    } else if backup.is_file() {
        Ok(vec![backup.to_path_buf()])
    } else {
        Ok(Vec::new())
    }
}

pub(super) fn put_back(root: &Path, originals: &Path, backups: &[PathBuf]) -> (usize, Vec<String>) {
    let mut moved = 0;
    let mut failed = Vec::new();
    for backup in backups {
        let Ok(inside) = backup.strip_prefix(originals) else {
            continue;
        };
        let target = root.join(inside);
        match std::fs::rename(backup, &target) {
            Ok(()) => moved += 1,
            Err(e) => failed.push(format!("could not put back '{}': {e}", target.display())),
        }
    }
    (moved, failed)
}

fn same_bytes(a: &Path, b: &Path) -> bool {
    let len = |p: &Path| std::fs::metadata(p).map(|m| m.len()).ok();
    len(a) == len(b) && std::fs::read(a).is_ok_and(|x| std::fs::read(b).is_ok_and(|y| x == y))
}

fn retire_stale_backup(cx: &Context, backup: &Path) -> Result<(), String> {
    let kept = backups_in(backup).map_err(|e| e.to_string())?;
    let still_current = kept.iter().all(|file| {
        file.strip_prefix(&cx.originals)
            .is_ok_and(|inside| same_bytes(file, &cx.root.join(inside)))
    });
    if still_current {
        return Ok(());
    }
    let inside = backup
        .strip_prefix(&cx.originals)
        .map_err(|e| e.to_string())?;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let aside = cx
        .state
        .join(REPLACED_DIR)
        .join(nanos.to_string())
        .join(inside);
    if let Some(parent) = aside.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::rename(backup, &aside).map_err(|e| e.to_string())?;
    info!(
        kept_at = %aside.display(),
        "The custom mod was replaced since the last backup; the older original is kept aside"
    );
    Ok(())
}

fn overlay_originals(backup: &Path, work: &Path) -> Result<Vec<PathBuf>, String> {
    let Some(kept) = child_ci(backup, "WAD") else {
        return Ok(Vec::new());
    };
    let work_wad = work.join("WAD");
    copy_tree(&kept, &work_wad).map_err(|e| e.to_string())?;
    Ok(files_in(&kept)
        .map_err(|e| e.to_string())?
        .iter()
        .filter_map(|file| file.strip_prefix(&kept).ok())
        .map(|relative| work_wad.join(relative))
        .collect())
}

fn take_back(cx: &Context, backup: &Path) -> Result<(), String> {
    let kept = backups_in(backup).map_err(|e| e.to_string())?;
    let (_, failed) = put_back(cx.root, &cx.originals, &kept);
    match failed.into_iter().next() {
        Some(first) => Err(first),
        None => Ok(()),
    }
}

pub(super) fn repair_one(
    path: &Path,
    package: Package,
    cx: &Context,
    repairer: &mut Repairer,
    ours: bool,
) -> Result<Verdict, String> {
    if cx.work.exists() {
        std::fs::remove_dir_all(&cx.work).map_err(|e| e.to_string())?;
    }
    let relative = path.strip_prefix(cx.root).unwrap_or(path);
    let backup = cx.originals.join(relative);
    let from_original = ours && backup.exists();
    let source = if from_original && package == Package::Archive {
        backup.as_path()
    } else {
        path
    };
    if package != Package::Directory {
        let needed = unpacked_size(source)
            .saturating_mul(2)
            .saturating_add(STAGING_HEADROOM);
        if let Ok(free) = get_disk_free_space(cx.state) {
            if free < needed {
                return Err(format!(
                    "not enough free disk space ({free} bytes) to repair a mod that needs {needed}"
                ));
            }
        }
    }
    let mut originals_in_work = Vec::new();
    match package {
        Package::Archive => {
            let file = std::fs::File::open(source).map_err(|e| e.to_string())?;
            safe_extract_zip(std::io::BufReader::new(file), &cx.work, &CUSTOM_MOD_LIMITS)
                .map_err(|e| e.to_string())?;
        }
        Package::Directory => {
            let wad_dir = child_ci(path, "WAD").ok_or("mod folder without WAD")?;
            copy_tree(&wad_dir, &cx.work.join("WAD")).map_err(|e| e.to_string())?;
            if from_original {
                originals_in_work = overlay_originals(&backup, &cx.work)?;
            }
        }
        Package::ModPkg => {
            let name = path
                .file_stem()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            unpack_modpkg(path, &name, &cx.work, &Default::default())?;
        }
    }

    let wads = mod_wads(&cx.work);
    let own = mod_hashes(&wads);
    let mut changed = Vec::new();
    let mut relinked = 0;
    let mut dangling = Vec::new();
    let mut formats = std::collections::BTreeSet::new();
    for wad in &wads {
        match repairer.unknown_formats(wad) {
            Ok(found) => formats.extend(found),
            Err(e) => debug!(mod_path = %path.display(), error = %e, "Asset formats not checked"),
        }
        let checked = repairer
            .check_and_repair(wad, &own)
            .map_err(|e| e.to_string())?;
        let repair = checked.repair.map_err(|e| e.to_string())?;
        if !repair.relinks.is_empty() {
            relinked += repair.relinks.len();
            debug!(mod_path = %path.display(), wad = %wad.display(), relinks = ?repair.relinks, "Custom mod references relinked");
            changed.extend(repair.files);
        }
        dangling.extend(checked.compat.dangling);
    }

    if !formats.is_empty() {
        let formats: Vec<String> = formats.iter().map(ToString::to_string).collect();
        warn!(
            mod_path = %path.display(),
            formats = ?formats,
            "Custom mod carries asset formats the installed game no longer uses; those parts may not show in game"
        );
    }
    if !dangling.is_empty() {
        warn!(
            mod_path = %path.display(),
            dangling = ?dangling,
            "Custom mod links files the installed game no longer has and has no single successor; it stays as it is and is not injected"
        );
        return Ok(Verdict::Incompatible);
    }
    if changed.is_empty() {
        if from_original {
            take_back(cx, &backup)?;
            info!(mod_path = %path.display(), "Custom mod no longer needs its repair; its original file is back");
        }
        return Ok(Verdict::Compatible);
    }

    match package {
        Package::ModPkg => {
            info!(
                mod_path = %path.display(),
                references = relinked,
                "Custom mod package needs repairs for the installed patch; they are applied to its prepared copy on each injection"
            );
            return Ok(Verdict::RepairedOnEachInjection);
        }
        Package::Archive => {
            let partial = PathBuf::from(format!("{}.partial", path.display()));
            let replaced = zip_tree(&cx.work, &partial).and_then(|()| {
                if !ours {
                    retire_stale_backup(cx, &backup)?;
                }
                if !backup.exists() {
                    copy_to_originals(path, cx.root, &cx.originals).map_err(|e| e.to_string())?;
                }
                std::fs::rename(&partial, path).map_err(|e| e.to_string())
            });
            if let Err(e) = replaced {
                let _ = std::fs::remove_file(&partial); // ignore-ok: the packing, backup or rename error is what gets reported
                return Err(e);
            }
        }
        Package::Directory => {
            if !ours {
                retire_stale_backup(cx, &backup)?;
            }
            let work_wad = cx.work.join("WAD");
            let wad_dir = child_ci(path, "WAD").ok_or("WAD folder vanished")?;
            changed.extend(originals_in_work);
            changed.sort();
            changed.dedup();
            for file in &changed {
                let relative = file.strip_prefix(&work_wad).map_err(|e| e.to_string())?;
                let target = wad_dir.join(relative);
                let inside = target.strip_prefix(cx.root).map_err(|e| e.to_string())?;
                if !cx.originals.join(inside).exists() {
                    copy_to_originals(&target, cx.root, &cx.originals)
                        .map_err(|e| e.to_string())?;
                }
                let bytes = std::fs::read(file).map_err(|e| e.to_string())?;
                atomic_write(&target, &bytes, true).map_err(|e| e.to_string())?;
            }
        }
    }
    info!(
        mod_path = %path.display(),
        references = relinked,
        backup = %cx.originals.display(),
        "Custom mod repaired for the installed patch"
    );
    Ok(Verdict::Repaired)
}
