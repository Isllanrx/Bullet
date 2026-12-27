use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use bullet_wad::error::WadError;
use bullet_wad::hash::wad_path_hash;
use bullet_wad::writer::{WriterEntry, optimal_raw, payload_is, prop_payload, whole_payload};
use bullet_wad::{dds_to_tex, is_dds};
use tracing::{debug, info, warn};

use crate::build::overlay_builder::GameWad;
use crate::build::wadalign::borrow::prop_file_references;
use crate::build::wadalign::stats::{self, Failure};
use crate::error::InjectError;

mod names;

type Entries = BTreeMap<u64, WriterEntry>;
type Paths = BTreeMap<u64, String>;

struct Mount<'a> {
    name: &'a str,
    entries: &'a mut Entries,
    paths: &'a mut Paths,
}

fn renamed_to_tex(path: &str) -> Option<String> {
    let (stem, extension) = path.rsplit_once('.')?;
    extension
        .eq_ignore_ascii_case("dds")
        .then(|| format!("{stem}.tex"))
}

fn named_by_own_bins(mounts: &[Mount<'_>]) -> Result<HashSet<u64>, WadError> {
    let mut named = HashSet::new();
    for bin in mounts
        .iter()
        .flat_map(|mount| mount.entries.values().filter_map(prop_payload))
    {
        let (files, texts) = prop_file_references(&bin)?;
        named.extend(files);
        named.extend(
            texts
                .iter()
                .map(|text| wad_path_hash(&String::from_utf8_lossy(text))),
        );
    }
    Ok(named)
}

fn current_names(
    game: &BTreeMap<String, GameWad>,
    mod_name: &str,
    mounts: &[Mount<'_>],
    unknown: Vec<BTreeSet<u64>>,
    cancel: &AtomicBool,
) -> BTreeMap<u64, String> {
    let mut found = BTreeMap::new();
    let (mut unread, mut first_error) = (0usize, None);
    for (mount, mut wanted) in mounts.iter().zip(unknown) {
        wanted.retain(|hash| {
            let path = mount.paths.get(hash);
            let Some(path) = path.filter(|path| wad_path_hash(path) == *hash) else {
                return true;
            };
            found.extend(renamed_to_tex(path).map(|name| (*hash, name)));
            false
        });
        let Some(game_wad) = game.get(mount.name).filter(|_| !wanted.is_empty()) else {
            continue;
        };
        let errors = names::find(game_wad, mount.name, &wanted, &mut found, cancel);
        unread += errors.len();
        first_error = first_error.or_else(|| errors.into_iter().next());
    }
    if let Some(first_error) = first_error {
        stats::failed(Failure::GameRead);
        warn!(
            mod_name = %mod_name,
            unread,
            first_error = %first_error,
            "Game bins could not be read while looking for renamed textures; some old textures of the mod may stay out"
        );
    }
    found
}

pub(super) fn convert<'a>(
    game: &BTreeMap<String, GameWad>,
    mod_name: &str,
    mounts: impl Iterator<Item = (&'a String, &'a mut Entries, &'a mut Paths)>,
    cancel: &AtomicBool,
) -> Result<(), InjectError> {
    let started = Instant::now();
    let mut mounts: Vec<Mount<'a>> = mounts
        .map(|(name, entries, paths)| Mount {
            name,
            entries,
            paths,
        })
        .collect();
    let in_game = |hash: u64| game.values().any(|wad| wad.contains(hash));
    let mut unknown: Vec<BTreeSet<u64>> = mounts
        .iter()
        .map(|mount| {
            let own = game.get(mount.name);
            mount
                .entries
                .iter()
                .filter(|(hash, entry)| {
                    own.is_none_or(|wad| !wad.contains(**hash))
                        && payload_is(entry, is_dds)
                        && !in_game(**hash)
                })
                .map(|(hash, _)| *hash)
                .collect()
        })
        .collect();
    if unknown.iter().all(BTreeSet::is_empty) {
        return Ok(());
    }
    let named = match named_by_own_bins(&mounts) {
        Ok(named) => named,
        Err(e) => {
            warn!(
                mod_name = %mod_name,
                error = %e,
                "A bin of the mod could not be read, so its old textures cannot be told from the ones it uses; they are left as they are"
            );
            return Ok(());
        }
    };
    for hashes in &mut unknown {
        hashes.retain(|hash| !named.contains(hash));
    }
    let candidates: usize = unknown.iter().map(BTreeSet::len).sum();
    let mut renamed = current_names(game, mod_name, &mounts, unknown, cancel);
    if cancel.load(Ordering::Relaxed) {
        return Err(InjectError::Cancelled);
    }
    renamed.retain(|_, name| {
        let hash = wad_path_hash(name);
        in_game(hash) && !mounts.iter().any(|mount| mount.entries.contains_key(&hash))
    });

    let (mut converted, mut refused, mut first_error) = (0usize, 0usize, None);
    for (old, name) in &renamed {
        let Some(entry) = mounts.iter().find_map(|mount| mount.entries.get(old)) else {
            continue;
        };
        let tex = whole_payload(entry)
            .ok_or(WadError::InvalidTexture("its payload does not decode"))
            .and_then(|dds| dds_to_tex(&dds));
        let replacement = match tex {
            Ok(tex) => {
                converted += 1;
                Some(optimal_raw(tex).map_err(|e| {
                    InjectError::Overlay(format!("could not pack the converted '{name}': {e}"))
                })?)
            }
            Err(e) => {
                refused += 1;
                first_error.get_or_insert_with(|| format!("{name}: {e}"));
                None
            }
        };
        let new = wad_path_hash(name);
        for mount in &mut mounts {
            if mount.entries.remove(old).is_none() {
                continue;
            }
            let had_path = mount.paths.remove(old).is_some();
            if let Some(entry) = &replacement {
                mount.entries.insert(new, entry.clone());
                if had_path {
                    mount.paths.insert(new, name.clone());
                }
            }
        }
    }

    if converted > 0 {
        info!(
            mod_name = %mod_name,
            converted,
            "Old textures of the mod were converted to the format and names the game now uses"
        );
    }
    if let Some(first_error) = first_error {
        warn!(
            mod_name = %mod_name,
            refused,
            first_error = %first_error,
            "Old textures of the mod are in a format that cannot be converted; the game's own textures stay"
        );
    }
    debug!(
        mod_name = %mod_name,
        candidates,
        converted,
        refused,
        elapsed_ms = started.elapsed().as_millis(),
        "Mod checked for textures made before the game renamed them"
    );
    Ok(())
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod real_tests;
