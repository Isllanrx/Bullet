use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::UNIX_EPOCH;

use xxhash_rust::xxh3::Xxh3;

use crate::build::overlay_builder::{OVERLAY_BUILDER_REVISION, game_identity};
use crate::build::wadalign::active_map_id;
use crate::build::wadalign::borrow::banks::donor_map;
use crate::build::wadalign::borrow::pool::skips_unloaded_donors;

const FORMAT_REVISION: u32 = 1;
const READ_BYTES: usize = 1 << 20;
const REMEMBERED_FILES: usize = 16_384;

type Stamp = (u64, u128);

static DIGESTS: Mutex<BTreeMap<PathBuf, (Stamp, u128)>> = Mutex::new(BTreeMap::new());

pub(super) type MapRules = (u32, bool);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlanKey {
    pub(super) hash: u128,
}

fn map_rules() -> MapRules {
    let map_id = active_map_id();
    (donor_map(map_id), skips_unloaded_donors(map_id))
}

fn planner_revision(hasher: &mut Xxh3) {
    hasher.update(&FORMAT_REVISION.to_le_bytes());
    hasher.update(env!("CARGO_PKG_VERSION").as_bytes());
    hasher.update(&[0]);
    hasher.update(option_env!("BULLET_BUILD").unwrap_or_default().as_bytes());
    hasher.update(&[0]);
    hasher.update(&OVERLAY_BUILDER_REVISION.to_le_bytes());
}

#[must_use]
pub(super) fn epoch() -> u32 {
    let mut hasher = Xxh3::new();
    planner_revision(&mut hasher);
    (hasher.digest() & u64::from(u32::MAX)) as u32
}

fn content_digest(path: &Path, stamp: Stamp, stop: &dyn Fn() -> bool) -> std::io::Result<u128> {
    let remembered = DIGESTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(path)
        .filter(|(seen, _)| *seen == stamp)
        .map(|(_, digest)| *digest);
    if let Some(digest) = remembered {
        return Ok(digest);
    }
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Xxh3::new();
    let mut buffer = vec![0u8; READ_BYTES];
    loop {
        if stop() {
            return Err(std::io::ErrorKind::Interrupted.into());
        }
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(buffer.get(..read).unwrap_or(&buffer));
    }
    let digest = hasher.digest128();
    let mut digests = DIGESTS.lock().unwrap_or_else(PoisonError::into_inner);
    if digests.len() >= REMEMBERED_FILES {
        digests.clear();
    }
    digests.insert(path.to_path_buf(), (stamp, digest));
    Ok(digest)
}

fn folder_identity(hasher: &mut Xxh3, root: &Path, stop: &dyn Fn() -> bool) -> std::io::Result<()> {
    let mut files: Vec<(String, u64, u128)> = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(&dir)? {
            let entry = entry?;
            let path = entry.path();
            let meta = entry.metadata()?;
            if meta.is_dir() {
                pending.push(path);
                continue;
            }
            let modified = meta
                .modified()?
                .duration_since(UNIX_EPOCH)
                .map_or(0, |since| since.as_nanos());
            let relative = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            let digest = content_digest(&path, (meta.len(), modified), stop)?;
            files.push((relative, meta.len(), digest));
        }
    }
    files.sort();
    hasher.update(&(files.len() as u64).to_le_bytes());
    for (relative, len, digest) in files {
        hasher.update(relative.as_bytes());
        hasher.update(&[0]);
        hasher.update(&len.to_le_bytes());
        hasher.update(&digest.to_le_bytes());
    }
    Ok(())
}

#[must_use]
pub fn plan_key(
    game_dir: &Path,
    mods_dir: &Path,
    mods: &[String],
    stop: &dyn Fn() -> bool,
) -> Option<PlanKey> {
    key_for(game_dir, mods_dir, mods, map_rules(), stop)
}

pub(super) fn key_for(
    game_dir: &Path,
    mods_dir: &Path,
    mods: &[String],
    map: MapRules,
    stop: &dyn Fn() -> bool,
) -> Option<PlanKey> {
    let game = game_identity(game_dir)?;
    let mut hasher = Xxh3::new();
    planner_revision(&mut hasher);
    for part in game_dir.components() {
        hasher.update(part.as_os_str().to_string_lossy().to_lowercase().as_bytes());
        hasher.update(&[0]);
    }
    hasher.update(&[0]);
    hasher.update(&game.to_le_bytes());
    hasher.update(&map.0.to_le_bytes());
    hasher.update(&[u8::from(map.1)]);
    hasher.update(&(mods.len() as u64).to_le_bytes());
    for name in mods {
        hasher.update(name.as_bytes());
        hasher.update(&[0]);
        folder_identity(&mut hasher, &mods_dir.join(name), stop).ok()?;
    }
    Some(PlanKey {
        hash: hasher.digest128(),
    })
}
