use super::*;
use bullet_wad::error::WadError;

#[derive(Debug)]
pub struct Checked {
    pub compat: ModCompat,
    pub repair: Result<Repair, InjectError>,
    pub missing_assets: BTreeSet<String>,
    pub not_repaired: BTreeMap<&'static str, usize>,
    pub game_unread: bool,
}

type Written = Result<Vec<PathBuf>, InjectError>;

struct Inspected {
    place: Place,
    bytes: Vec<u8>,
}

enum Place {
    File(PathBuf),
    Entry(u64),
}

struct Pass {
    own: HashSet<u64>,
    before: ModCompat,
    after: ModCompat,
    missing: BTreeSet<String>,
    relinks: Vec<Relink>,
    replaced: Vec<Inspected>,
}

impl Repairer<'_> {
    pub fn repair(&mut self, wad: &Path, mod_hashes: &HashSet<u64>) -> Result<Repair, InjectError> {
        self.check_and_repair(wad, mod_hashes)?.repair
    }

    pub fn check_and_repair(
        &mut self,
        wad: &Path,
        mod_hashes: &HashSet<u64>,
    ) -> Result<Checked, InjectError> {
        let started = std::time::Instant::now();
        let unread = self.unread;
        self.not_relinked.clear();
        let checked = if wad.is_dir() {
            self.pass_over_folder(wad, mod_hashes)
        } else {
            self.pass_over_wad(wad, mod_hashes)
        };
        let game_unread = self.unread > unread;
        self.report_unread(wad, unread);
        let (pass, written) = checked?;
        let (compat, repair) = match written {
            Ok(files) => (
                pass.after,
                Ok(Repair {
                    relinks: pass.relinks,
                    files,
                }),
            ),
            Err(e) => (pass.before, Err(e)),
        };
        debug!(
            wad = %wad.display(),
            props_checked = compat.props_checked,
            entries_skipped = compat.entries_skipped,
            unreadable = compat.unreadable.len(),
            dangling = compat.dangling.len(),
            first_dangling = compat.dangling.first().map(String::as_str).unwrap_or_default(),
            relinks = repair.as_ref().map_or(0, |done| done.relinks.len()),
            missing_assets = pass.missing.len(),
            not_relinked = ?self.not_relinked,
            elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            "Mod bins checked and relinked"
        );
        Ok(Checked {
            compat,
            repair,
            missing_assets: pass.missing,
            not_repaired: self.not_relinked.clone(),
            game_unread,
        })
    }

    fn inspect(
        &mut self,
        name: &str,
        place: Place,
        bytes: &[u8],
        pass: &mut Pass,
    ) -> Result<(), WadError> {
        let game_hashes = self.game_hashes;
        let own = &pass.own;
        let resolvable = |hash: u64| game_hashes.contains(&hash) || own.contains(&hash);
        inspect_links(name, bytes, &resolvable, &mut pass.before);
        match self.repair_prop(bytes, own, &mut pass.missing)? {
            Some((fixed, relinks)) => {
                inspect_links(name, &fixed, &resolvable, &mut pass.after);
                pass.relinks.extend(relinks);
                pass.replaced.push(Inspected {
                    place,
                    bytes: fixed,
                });
            }
            None => inspect_links(name, bytes, &resolvable, &mut pass.after),
        }
        Ok(())
    }

    fn pass_over_folder(
        &mut self,
        wad: &Path,
        mod_hashes: &HashSet<u64>,
    ) -> Result<(Pass, Written), InjectError> {
        let files = files_under(wad).map_err(|e| {
            InjectError::Overlay(format!("mod folder unreadable '{}': {e}", wad.display()))
        })?;
        let mut pass = Pass::new(
            mod_hashes,
            files
                .iter()
                .map(|(relative, _)| relative_path_hash(relative)),
        );
        for (relative, path) in files {
            if !ends_with_ci(&relative, ".bin") {
                continue;
            }
            match std::fs::read(&path) {
                Ok(bytes) if is_prop_bytes(&bytes) => self
                    .inspect(&relative, Place::File(path), &bytes, &mut pass)
                    .map_err(|e| repair_error(wad, &e))?,
                Ok(_) => pass.skipped(),
                Err(e) => pass.unreadable(format!("{relative}: {e}")),
            }
        }
        let written = write_files(&pass.replaced);
        Ok((pass, written))
    }

    fn pass_over_wad(
        &mut self,
        wad: &Path,
        mod_hashes: &HashSet<u64>,
    ) -> Result<(Pass, Written), InjectError> {
        let file = WadFile::open(wad).map_err(|e| {
            InjectError::Overlay(format!("mod WAD unreadable '{}': {e}", wad.display()))
        })?;
        let mut entries: Vec<(usize, u64)> = file.toc().map(|e| (e.offset, e.path_hash)).collect();
        entries.sort_unstable();
        let mut pass = Pass::new(mod_hashes, entries.iter().map(|(_, hash)| *hash));
        for (_, hash) in entries {
            let entry = format!("{hash:016x}");
            let bytes = match starts_as_prop(&file, hash) {
                Ok(false) => {
                    pass.skipped();
                    continue;
                }
                Ok(true) => file.read(hash),
                Err(e) => Err(e),
            };
            match bytes {
                Ok(Some(bytes)) => self
                    .inspect(&entry, Place::Entry(hash), &bytes, &mut pass)
                    .map_err(|e| repair_error(wad, &e))?,
                Ok(None) => pass.unreadable(format!("{entry}: missing from its own table")),
                Err(e) => pass.unreadable(format!("{entry}: {e}")),
            }
        }
        let written = rewrite_wad(wad, file, &pass.replaced);
        Ok((pass, written))
    }
}

impl Pass {
    fn new(mod_hashes: &HashSet<u64>, here: impl Iterator<Item = u64>) -> Self {
        Self {
            own: mod_hashes.iter().copied().chain(here).collect(),
            before: ModCompat::default(),
            after: ModCompat::default(),
            missing: BTreeSet::new(),
            relinks: Vec::new(),
            replaced: Vec::new(),
        }
    }

    fn skipped(&mut self) {
        self.before.entries_skipped += 1;
        self.after.entries_skipped += 1;
    }

    fn unreadable(&mut self, what: String) {
        self.before.unreadable.push(what.clone());
        self.after.unreadable.push(what);
    }
}

fn repair_error(path: &Path, e: &dyn std::fmt::Display) -> InjectError {
    InjectError::Overlay(format!("repair of '{}': {e}", path.display()))
}

fn write_files(replaced: &[Inspected]) -> Written {
    let mut files = Vec::with_capacity(replaced.len());
    for part in replaced {
        if let Place::File(path) = &part.place {
            bullet_platform::fs::atomic_write(path, &part.bytes, true)
                .map_err(|e| repair_error(path, &e))?;
            files.push(path.clone());
        }
    }
    Ok(files)
}

fn rewrite_wad(wad: &Path, file: WadFile, replaced: &[Inspected]) -> Written {
    if replaced.is_empty() {
        return Ok(Vec::new());
    }
    let mut writer = WadWriter::new(*file.signature());
    let source = writer.add_source(wad);
    for entry in file.toc() {
        writer.insert(entry.path_hash, WriterEntry::from_wad(source, entry));
    }
    for part in replaced {
        if let Place::Entry(hash) = part.place {
            let entry = optimal_raw(part.bytes.clone()).map_err(|e| repair_error(wad, &e))?;
            writer.insert(hash, entry);
        }
    }
    let rewritten = wad.with_extension("relinked");
    let written = writer
        .write_to_file(&rewritten, &|| false)
        .map_err(|e| repair_error(wad, &e));
    drop(file);
    if let Err(e) = written.and_then(|_| {
        std::fs::rename(&rewritten, wad).map_err(|e| {
            InjectError::Overlay(format!("could not replace '{}': {e}", wad.display()))
        })
    }) {
        let _ = std::fs::remove_file(&rewritten); // ignore-ok: the write or rename error is what gets reported
        return Err(e);
    }
    Ok(vec![wad.to_path_buf()])
}

#[cfg(test)]
mod tests;
