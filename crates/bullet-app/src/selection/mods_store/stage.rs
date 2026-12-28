use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use super::*;

static STAGING_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
static PARTIAL_SEQ: AtomicU64 = AtomicU64::new(1);

pub(super) fn archive_stamp(path: &Path) -> String {
    match std::fs::metadata(path) {
        Ok(meta) => {
            let mtime = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_secs());
            format!("{}:{mtime}", meta.len())
        }
        Err(_) => String::new(),
    }
}

pub(crate) const STAGING_HEADROOM: u64 = 512 * 1024 * 1024;

pub(crate) fn unpacked_size(path: &Path) -> u64 {
    let on_disk = std::fs::metadata(path).map_or(0, |m| m.len());
    let declared = if is_modpkg_file(path) {
        read_modpkg(path).ok().map(|package| package.total_size())
    } else {
        std::fs::File::open(path)
            .ok()
            .and_then(|file| bullet_wad::fantome::open_archive(std::io::BufReader::new(file)).ok())
            .map(|mut archive| {
                (0..archive.len())
                    .filter_map(|i| archive.by_index_raw(i).ok().map(|entry| entry.size()))
                    .fold(0, u64::saturating_add)
            })
    };
    declared.unwrap_or(0).max(on_disk)
}

struct Stoppable<'a, R> {
    inner: R,
    stop: &'a AtomicBool,
}

impl<R: std::io::Read> std::io::Read for Stoppable<'_, R> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        if self.stop.load(Ordering::SeqCst) {
            return Err(std::io::Error::other("the extraction was stopped"));
        }
        self.inner.read(buffer)
    }
}

impl<R: std::io::Seek> std::io::Seek for Stoppable<'_, R> {
    fn seek(&mut self, position: std::io::SeekFrom) -> std::io::Result<u64> {
        self.inner.seek(position)
    }
}

pub(super) fn is_modpkg_file(path: &Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 8];
    std::fs::File::open(path).is_ok_and(|mut file| file.read_exact(&mut head).is_ok())
        && bullet_wad::modpkg::is_modpkg(&head)
}

pub(super) fn read_modpkg(
    path: &Path,
) -> Result<bullet_wad::modpkg::ModPkg, bullet_wad::error::WadError> {
    let file = std::fs::File::open(path).map_err(|source| bullet_wad::error::WadError::FileIo {
        path: path.display().to_string(),
        source,
    })?;
    let _archive = tracing::info_span!("mod_archive", path = %path.display()).entered();
    bullet_wad::modpkg::ModPkg::read_index(std::io::BufReader::new(file))
}

pub(crate) fn unpack_modpkg(
    path: &Path,
    name: &str,
    into: &Path,
    stop: &AtomicBool,
) -> Result<usize, String> {
    let failed = |e: &dyn std::fmt::Display| format!("mod package '{}': {e}", path.display());
    let package = read_modpkg(path).map_err(|e| failed(&e))?;
    let file = std::fs::File::open(path).map_err(|e| failed(&e))?;
    let wads = tracing::info_span!("mod_archive", path = %path.display())
        .in_scope(|| package.all_wads(std::io::BufReader::new(Stoppable { inner: file, stop })))
        .map_err(|e| failed(&e))?;
    let wad_dir = into.join("WAD");
    std::fs::create_dir_all(&wad_dir).map_err(|e| failed(&e))?;
    std::fs::create_dir_all(into.join("META")).map_err(|e| failed(&e))?;
    let manifest = serde_json::json!({ "Name": name }).to_string();
    std::fs::write(into.join("META").join("info.json"), manifest).map_err(|e| failed(&e))?;
    for (stem, entries) in &wads {
        let mut writer = bullet_wad::WadWriter::default();
        for (hash, entry) in entries {
            writer.insert(*hash, entry.clone());
        }
        writer
            .write_to_file(&wad_dir.join(format!("{stem}.wad.client")), &|| {
                stop.load(Ordering::SeqCst)
            })
            .map_err(|e| failed(&e))?;
    }
    Ok(wads.len() + 1)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Staging {
    ForTheArm,
    InBackground,
}

pub(super) fn make_room<E>(
    mods_dir: &Path,
    in_use: &[String],
    staging: Staging,
    needed: u64,
    free_space: &dyn Fn() -> Result<u64, E>,
) -> Result<u64, E> {
    let mut free = free_space()?;
    let recent = kept::kept_in(mods_dir, in_use, false);
    let only_this_arm = (staging == Staging::ForTheArm).then(|| in_use.to_vec());
    for keep in std::iter::once(recent).chain(only_this_arm) {
        if free >= needed {
            break;
        }
        remove_stale_staged(mods_dir, &keep);
        free = free_space()?;
    }
    Ok(free)
}

fn discard(folder: &Path) -> Result<(), String> {
    if !folder.exists() {
        return Ok(());
    }
    std::fs::remove_dir_all(folder)
        .map_err(|e| format!("could not clear '{}': {e}", folder.display()))
}

fn build_in_place(
    mods_dir: &Path,
    name: &str,
    build: impl FnOnce(&Path) -> Result<usize, String>,
) -> Result<usize, String> {
    let seq = PARTIAL_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let partial = mods_dir.join(format!("{STAGED_PREFIX}{pid:x}_{seq}.partial"));
    let dst = mods_dir.join(name);
    discard(&partial)?;
    discard(&dst)?;
    let built = build(&partial).and_then(|files| {
        std::fs::rename(&partial, &dst)
            .map_err(|e| format!("could not move the extraction into place: {e}"))?;
        Ok(files)
    });
    if built.is_err() {
        // ignore-ok: removing our own unfinished extraction; the failure itself is returned.
        let _ = std::fs::remove_dir_all(&partial);
    }
    built
}

pub(super) fn stage_one(
    entry: &ModEntry,
    mods_dir: &Path,
    in_use: &[String],
    staging: Staging,
    stop: &AtomicBool,
) -> Result<String, String> {
    match entry.package {
        ModPackage::Directory => {
            let content = kept::content_of(&entry.path)
                .map_err(|e| format!("could not read '{}': {e}", entry.path.display()))?;
            let name = staged_name(&entry.id, &format!("dir:{:x}", content.stamp));
            if is_valid_mod_dir(&mods_dir.join(&name)) {
                return Ok(name);
            }
            build_in_place(mods_dir, &name, |partial| {
                mirror_tree(&entry.path, partial)
                    .map(|stats| stats.linked + stats.copied)
                    .map_err(|e| e.to_string())
            })?;
            Ok(name)
        }
        ModPackage::Archive => {
            let name = staged_name(&entry.id, &archive_stamp(&entry.path));
            let dst = mods_dir.join(&name);
            if is_valid_mod_dir(&dst) {
                debug!(mod_id = %entry.id, staged = %name, "Archive already extracted; reusing it");
                return Ok(name);
            }

            let unpacked = unpacked_size(&entry.path);
            if unpacked > CUSTOM_MOD_LIMITS.max_total_bytes {
                return Err(format!(
                    "the archive declares {unpacked} bytes, more than a mod may unpack to"
                ));
            }
            let needed = unpacked.saturating_add(STAGING_HEADROOM);
            match make_room(mods_dir, in_use, staging, needed, &|| {
                bullet_platform::fs::get_disk_free_space(mods_dir)
            }) {
                Ok(free) if free < needed => {
                    return Err(format!(
                        "not enough free disk space ({free} bytes) to unpack {unpacked} bytes"
                    ));
                }
                Ok(_) => {}
                Err(e) => {
                    debug!(mod_id = %entry.id, error = %e, "Free disk space unknown; unpacking without the check")
                }
            }

            let started = std::time::Instant::now();
            let files = build_in_place(mods_dir, &name, |partial| {
                let files = if is_modpkg_file(&entry.path) {
                    unpack_modpkg(&entry.path, &entry.name, partial, stop)?
                } else {
                    let file = std::fs::File::open(&entry.path)
                        .map_err(|e| format!("could not open '{}': {e}", entry.path.display()))?;
                    let reader = std::io::BufReader::new(Stoppable { inner: file, stop });
                    safe_extract_zip(reader, partial, &CUSTOM_MOD_LIMITS)
                        .map_err(|e| e.to_string())?
                };
                if !is_valid_mod_dir(partial) {
                    return Err(
                        "archive is not a mod the overlay builder accepts (META/info.json plus WAD/ or RAW/)"
                            .into(),
                    );
                }
                Ok(files)
            })?;
            info!(
                mod_id = %entry.id,
                staged = %name,
                files,
                bytes = unpacked,
                elapsed_ms = started.elapsed().as_millis(),
                "Custom mod archive extracted"
            );
            Ok(name)
        }
    }
}

pub fn stage_selected_keep_existing(
    catalog: &ModCatalog,
    selection: &ModSelection,
    champion_id: Option<ChampionId>,
    mods_dir: &Path,
    in_use: &[String],
    staging: Staging,
    stop: &AtomicBool,
) -> Vec<String> {
    let _guard = STAGING_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Err(e) = std::fs::create_dir_all(mods_dir) {
        error!(dir = %mods_dir.display(), error = %e, "Staging directory unavailable; no custom mod will load");
        return Vec::new();
    }

    let mut staged = Vec::new();
    let mut held = in_use.to_vec();
    for id in selection.ordered_ids(champion_id) {
        if stop.load(Ordering::SeqCst) {
            break;
        }
        let Some(entry) = catalog.find(id) else {
            warn!(mod_id = %id, "Selected custom mod is no longer on disk; skipping it");
            continue;
        };
        let started = std::time::Instant::now();
        match stage_one(entry, mods_dir, &held, staging, stop) {
            Ok(name) => {
                kept::note_used(&mods_dir.join(&name));
                held.push(name.clone());
                info!(
                    mod_id = %entry.id,
                    category = ?entry.category,
                    source = ?entry.source,
                    staged = %name,
                    elapsed_ms = started.elapsed().as_millis(),
                    "Custom mod staged"
                );
                staged.push(name);
            }
            Err(reason) if stop.load(Ordering::SeqCst) => {
                debug!(mod_id = %entry.id, reason = %reason, "Staging was stopped; nothing of it is kept");
            }
            Err(reason) => {
                warn!(mod_id = %entry.id, reason = %reason, "Custom mod could not be staged; skipping it");
            }
        }
    }
    staged
}

pub fn prune_stale_staged(mods_dir: &Path, keep: &[String]) {
    let _guard = STAGING_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let roomy = bullet_platform::fs::get_disk_free_space(mods_dir)
        .is_ok_and(|free| free >= kept::ROOMY_FREE_BYTES);
    let kept = kept::kept_in(mods_dir, keep, roomy);
    if kept.len() > keep.len() {
        debug!(
            extra = kept.len() - keep.len(),
            roomy, "Custom mod extractions used a moment ago stay on disk"
        );
    }
    remove_stale_staged(mods_dir, &kept);
}

pub fn stage_selected(
    catalog: &ModCatalog,
    selection: &ModSelection,
    champion_id: Option<ChampionId>,
    mods_dir: &Path,
) -> Vec<String> {
    let staged = stage_selected_keep_existing(
        catalog,
        selection,
        champion_id,
        mods_dir,
        &[],
        Staging::ForTheArm,
        &AtomicBool::new(false),
    );
    prune_stale_staged(mods_dir, &staged);
    staged
}

pub(super) fn remove_stale_staged(mods_dir: &Path, keep: &[String]) {
    let entries = match std::fs::read_dir(mods_dir) {
        Ok(entries) => entries,
        Err(e) => {
            warn!(dir = %mods_dir.display(), error = %e, "The staging folder could not be read; stale staged mods stay");
            return;
        }
    };
    let mut removed = 0usize;
    let mut failed = 0usize;
    let mut first_error: Option<String> = None;
    for entry in entries.flatten() {
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if !name.starts_with(STAGED_PREFIX) || keep.iter().any(|k| k == &name) {
            continue;
        }
        match std::fs::remove_dir_all(entry.path()) {
            Ok(()) => removed += 1,
            Err(e) => {
                failed += 1;
                first_error.get_or_insert_with(|| format!("{name}: {e}"));
            }
        }
    }
    if let Some(first_error) = first_error {
        warn!(
            failed,
            first_error, "Stale staged mods could not be removed"
        );
    }
    if removed > 0 {
        debug!(removed, "Stale staged custom mods removed");
    }
}
