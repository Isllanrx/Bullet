use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};

use bullet_wad::WadFile;
use bullet_wad::error::WadError;
use bullet_wad::hash::wad_path_hash;
use bullet_wad::prop::parse_prop_links;

use crate::build::overlay_builder::GameWad;
use crate::build::wadalign::borrow::prop_file_references;

const SKIN_SLOTS: u32 = 256;

fn character_bins(character: &str) -> impl Iterator<Item = u64> + '_ {
    let root = format!("data/characters/{character}/{character}.bin");
    let skin = move |slot| format!("data/characters/{character}/skins/skin{slot}.bin");
    std::iter::once(root)
        .chain((0..SKIN_SLOTS).map(skin))
        .map(|path| wad_path_hash(&path))
}

fn character_in(text: &str) -> Option<&str> {
    let name = match text.split_once("characters/") {
        Some((_, rest)) => rest.split('/').next()?,
        None => text,
    };
    let is_name = !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    is_name.then_some(name)
}

fn bins_named_by(text: &str, characters: &mut HashSet<String>) -> Vec<u64> {
    if text.starts_with("maps/mapgeometry/") {
        return vec![wad_path_hash(&format!("data/{text}.materials.bin"))];
    }
    match character_in(text) {
        Some(name) if characters.insert(name.to_owned()) => character_bins(name).collect(),
        _ => Vec::new(),
    }
}

fn links_and_texts(wad: &WadFile, bin: u64) -> Result<(Vec<String>, Vec<Vec<u8>>), WadError> {
    let data = wad.read(bin)?.ok_or(WadError::Internal(
        "an entry vanished from its own table of contents",
    ))?;
    Ok((parse_prop_links(&data)?, prop_file_references(&data)?.1))
}

pub(super) fn find(
    game_wad: &GameWad,
    mount: &str,
    wanted: &BTreeSet<u64>,
    found: &mut BTreeMap<u64, String>,
    cancel: &AtomicBool,
) -> Vec<String> {
    let wad = match WadFile::open(&game_wad.path) {
        Ok(wad) => wad,
        Err(e) => return vec![format!("{}: {e}", game_wad.path.display())],
    };
    let mut errors = Vec::new();
    let mut missing: BTreeSet<u64> = wanted.clone();
    let mut characters = HashSet::from([mount.to_owned()]);
    let mut texts_seen = HashSet::new();
    let mut bins_seen = HashSet::new();
    let mut pending: Vec<u64> = character_bins(mount)
        .chain([wad_path_hash(&format!(
            "data/maps/shipping/{mount}/{mount}.bin"
        ))])
        .collect();
    while !pending.is_empty() {
        let mut round: Vec<(usize, u64)> = pending
            .drain(..)
            .filter(|bin| bins_seen.insert(*bin))
            .filter_map(|bin| wad.entry(bin).map(|entry| (entry.offset, bin)))
            .collect();
        round.sort_unstable();
        for (_, bin) in round {
            if cancel.load(Ordering::Relaxed) {
                return errors;
            }
            let (links, texts) = match links_and_texts(&wad, bin) {
                Ok(read) => read,
                Err(e) => {
                    errors.push(format!("{} {bin:016x}: {e}", game_wad.path.display()));
                    continue;
                }
            };
            pending.extend(links.iter().map(|link| wad_path_hash(link)));
            for text in texts {
                let Ok(mut text) = String::from_utf8(text) else {
                    continue;
                };
                text.make_ascii_lowercase();
                if texts_seen.contains(&text) {
                    continue;
                }
                match text.strip_suffix(".tex") {
                    Some(stem) => {
                        let old = wad_path_hash(&format!("{stem}.dds"));
                        if missing.remove(&old) {
                            found.insert(old, text.clone());
                        }
                    }
                    None => pending.extend(bins_named_by(&text, &mut characters)),
                }
                texts_seen.insert(text);
            }
            if missing.is_empty() {
                return errors;
            }
        }
    }
    errors
}
