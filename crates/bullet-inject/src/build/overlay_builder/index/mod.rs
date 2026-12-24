use super::*;
use crate::mod_compat::{files_under, mod_files, mod_mount};
use crate::wadalign::stats::{self, Failure};
use bullet_wad::error::WadError;

const LEFT_OUT_LISTED: usize = 3;

#[derive(Debug)]
pub(super) struct LeftOut {
    file: PathBuf,
    cause: String,
}

impl LeftOut {
    pub(super) fn new(file: &Path, cause: String) -> Self {
        Self {
            file: file.to_path_buf(),
            cause,
        }
    }

    fn unread(file: &Path, what: &str, error: &WadError) -> Self {
        if may_read_later(error) {
            stats::failed(Failure::GameRead);
        }
        Self::new(file, format!("{what} '{}': {error}", file.display()))
    }

    fn unlisted(folder: &Path, source: std::io::Error) -> Self {
        let error = WadError::FileIo {
            path: folder.display().to_string(),
            source,
        };
        Self::unread(folder, "unreadable folder", &error)
    }
}

fn may_read_later(error: &WadError) -> bool {
    use std::io::ErrorKind;
    match error {
        WadError::FileIo { source, .. } | WadError::Decompression(source) => !matches!(
            source.kind(),
            ErrorKind::UnexpectedEof
                | ErrorKind::InvalidData
                | ErrorKind::InvalidInput
                | ErrorKind::Other
        ),
        _ => false,
    }
}

pub(super) fn report_left_out(name: &str, left_out: &[LeftOut]) -> InjectError {
    let described: Vec<String> = left_out
        .iter()
        .take(LEFT_OUT_LISTED)
        .map(|part| format!("{}: {}", part.file.display(), part.cause))
        .collect();
    warn!(
        mod_name = %name,
        left_out = left_out.len(),
        parts = ?described,
        "Parts of the mod were left out; everything else is armed"
    );
    let cause = left_out.first().map_or("", |part| part.cause.as_str());
    InjectError::Overlay(format!("mod '{name}': {cause}"))
}

pub(super) fn index_mod(mod_dir: &Path, name: &str) -> Result<ModIndex, LeftOut> {
    if !mod_dir.join("META").join("info.json").is_file() {
        return Err(LeftOut::new(
            mod_dir,
            format!("not a valid mod (no META/info.json): {}", mod_dir.display()),
        ));
    }
    let found = mod_files(mod_dir);
    if let Some(first) = found.ignored.first() {
        warn!(
            mod_name = %name,
            ignored = found.ignored.len(),
            first = %first.display(),
            "Files in the mod's WAD folder are not WADs; ignored"
        );
    }
    let mut left_out: Vec<LeftOut> = found
        .unreadable
        .into_iter()
        .map(|(folder, e)| LeftOut::unlisted(&folder, e))
        .collect();
    let mut mounts = BTreeMap::new();
    for file in found.wads {
        let read = if file.is_dir() {
            pack_folder(&file).map_err(|e| LeftOut::unread(&file, "unreadable folder", &e))
        } else {
            read_mod_wad(&file)
                .map(|entries| (entries, BTreeMap::new()))
                .map_err(|e| LeftOut::unread(&file, "unreadable WAD", &e))
        };
        match read {
            Ok((entries, paths)) => {
                mounts.insert(
                    mod_mount(&file),
                    ModMount {
                        file,
                        entries,
                        paths,
                    },
                );
            }
            Err(part) => left_out.push(part),
        }
    }
    Ok(ModIndex {
        name: name.to_owned(),
        mounts,
        left_out,
    })
}

pub(super) fn drop_unplaced_mounts(game: &GameIndexMap, index: &mut ModIndex) {
    let left_out = &mut index.left_out;
    index.mounts.retain(|mount, content| {
        if content.entries.is_empty() {
            return false;
        }
        let placed = game.contains_key(mount) || find_by_overlap(game, &content.entries).is_some();
        if !placed {
            left_out.push(LeftOut::new(
                &content.file,
                format!(
                    "no game WAD for '{mount}' (no name match, no shared entry); {} entries",
                    content.entries.len()
                ),
            ));
        }
        placed
    });
}

fn read_mod_wad(path: &Path) -> Result<BTreeMap<u64, WriterEntry>, WadError> {
    let wad = WadFile::open(path)?;
    let mut entries = BTreeMap::new();
    for entry in wad.toc() {
        let stored = wad.read_raw(entry)?;
        let hash = entry.path_hash;
        let converted = optimal_stored(entry, stored, || {
            wad.read(hash)?.ok_or(WadError::Internal(
                "an entry vanished from its own table of contents",
            ))
        })?;
        entries.insert(hash, converted);
    }
    Ok(entries)
}

type PackedFolder = (BTreeMap<u64, WriterEntry>, BTreeMap<u64, String>);

fn pack_folder(dir: &Path) -> Result<PackedFolder, WadError> {
    let io = |path: &Path| {
        let path = path.display().to_string();
        move |source| WadError::FileIo { path, source }
    };
    let mut entries = BTreeMap::new();
    let mut paths = BTreeMap::new();
    for (relative, file) in files_under(dir).map_err(io(dir))? {
        let bytes = std::fs::read(&file).map_err(io(&file))?;
        let hash = relative_path_hash(&relative);
        entries.insert(hash, optimal_raw(bytes)?);
        paths.insert(hash, relative);
    }
    Ok((entries, paths))
}

#[cfg(test)]
mod tests;
