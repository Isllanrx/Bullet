use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::Path;

use tracing::info;

const SOURCE_STAMP: &str = ".bullet-source";

pub(crate) fn extracted_mod_is_complete(mod_dir: &Path) -> bool {
    let Some(wad_dir) = ["WAD", "wad"]
        .iter()
        .map(|name| mod_dir.join(name))
        .find(|path| path.is_dir())
    else {
        return false;
    };
    std::fs::read_dir(wad_dir)
        .map(|entries| entries.flatten().any(|entry| entry.path().is_file()))
        .unwrap_or(false)
}

fn stamp_dir_recursive(dir: &Path, base: &Path, hasher: &mut DefaultHasher, depth: u8) {
    if depth > 16 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let path = entry.path();
        if ft.is_dir() {
            stamp_dir_recursive(&path, base, hasher, depth + 1);
        } else if ft.is_file() {
            path.strip_prefix(base)
                .unwrap_or(&path)
                .to_string_lossy()
                .hash(hasher);
            if let Ok(m) = entry.metadata() {
                m.len().hash(hasher);
                m.modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map_or(0u128, |d| d.as_nanos())
                    .hash(hasher);
            }
        }
    }
}

pub(crate) fn source_stamp(archive_path: &Path) -> std::io::Result<String> {
    let meta = std::fs::metadata(archive_path)?;
    if meta.is_dir() {
        let mut h = DefaultHasher::new();
        stamp_dir_recursive(archive_path, archive_path, &mut h, 0);
        return Ok(format!("dir:{:016x}", h.finish()));
    }
    let secs = meta
        .modified()?
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    Ok(format!("{}:{secs}", meta.len()))
}

pub(crate) fn prepare_mod_directory(archive_path: &Path, target_dir: &Path) -> std::io::Result<()> {
    let stamp = source_stamp(archive_path)?;
    if target_dir.exists() {
        let same = std::fs::read_to_string(target_dir.join(SOURCE_STAMP)).is_ok_and(|k| k == stamp);
        if same && extracted_mod_is_complete(target_dir) {
            return Ok(());
        }
        info!(mod_dir = %target_dir.display(), "The extracted mod is incomplete or its archive changed; extracting it again");
        std::fs::remove_dir_all(target_dir)?;
    }
    let mut raw = target_dir.as_os_str().to_owned();
    raw.push(".partial");
    let staging = std::path::PathBuf::from(raw);
    if staging.exists() {
        std::fs::remove_dir_all(&staging)?;
    }
    if archive_path.is_dir() {
        bullet_platform::fs::mirror_tree(archive_path, &staging).map_err(std::io::Error::other)?;
    } else {
        let file = std::fs::File::open(archive_path)?;
        bullet_platform::fs::safe_extract_zip(
            std::io::BufReader::new(file),
            &staging,
            &bullet_platform::fs::ExtractLimits::default(),
        )
        .map_err(std::io::Error::other)?;
    }
    std::fs::write(staging.join(SOURCE_STAMP), stamp)?;
    std::fs::rename(&staging, target_dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recursive_directory_stamp_changes_when_nested_file_changes() {
        let dir = std::env::temp_dir().join(format!("bullet_stamp_rec_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir); // ignore-ok: clean temp dir
        std::fs::create_dir_all(dir.join("WAD")).expect("wad dir");
        let file = dir.join("WAD/Zed.wad.client");
        std::fs::write(&file, b"v1").expect("write v1");
        let s1 = source_stamp(&dir).expect("stamp 1");
        std::fs::write(&file, b"v2-longer").expect("write v2");
        let s2 = source_stamp(&dir).expect("stamp 2");
        assert_ne!(s1, s2);
        let _ = std::fs::remove_dir_all(&dir); // ignore-ok: clean temp dir
    }
}
