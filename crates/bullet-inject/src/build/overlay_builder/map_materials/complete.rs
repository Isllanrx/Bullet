use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::atomic::AtomicBool;

use bullet_wad::align::{SlotSpec, align_zstd_chunk};
use bullet_wad::error::WadError;
use bullet_wad::hash::prop_key_hash;
use bullet_wad::prop::{
    DUMMY_INDEX_BASE, PropEntry, PropFile, dummy_entry_cost, entry_references, object_cost,
    pad_prop_exact, reference_values, serialize_prop_file,
};
use bullet_wad::wad::CompressionType;

use super::checkpoint;

const MATERIAL_CLASS: &str = "StaticMaterialDef";
const COMPRESSION_STEPS: usize = 8;

pub(super) type Names = BTreeMap<u32, String>;

pub(super) fn missing_from(file: &PropFile, names: &Names) -> BTreeSet<u32> {
    let present: HashSet<u32> = file.entries.iter().map(|entry| entry.key_hash).collect();
    names
        .keys()
        .filter(|key| !present.contains(key))
        .copied()
        .collect()
}

pub(super) fn take_from(
    donor: PropFile,
    file: &mut PropFile,
    missing: &mut BTreeSet<u32>,
) -> Result<(), WadError> {
    let mut offered: HashMap<u32, PropEntry> = donor
        .entries
        .into_iter()
        .map(|entry| (entry.key_hash, entry))
        .collect();
    for entry in &file.entries {
        offered.remove(&entry.key_hash);
    }
    let mut pending: Vec<u32> = missing.iter().copied().collect();
    while let Some(key) = pending.pop() {
        let Some(entry) = offered.remove(&key) else {
            continue;
        };
        missing.remove(&key);
        pending.extend(reference_values(&entry.body)?);
        file.entries.push(entry);
    }
    Ok(())
}

pub(super) fn has_room(file: &PropFile, slot: &SlotSpec) -> Result<bool, WadError> {
    let bytes = serialize_prop_file(file)?;
    Ok(leaves_padding(bytes.len(), slot.usz) && fits_padded(&bytes, slot))
}

pub(super) struct Smaller {
    pub(super) file: PropFile,
    pub(super) dropped: usize,
    pub(super) game_needs: bool,
}

pub(super) fn drop_unnamed(
    file: &PropFile,
    named: &Names,
    game_named: &Names,
    slot: &SlotSpec,
    cancel: &AtomicBool,
) -> Result<Option<Smaller>, WadError> {
    let spare = unnamed_materials(file, named, game_named)?;
    let mut len = serialize_prop_file(file)?.len();
    let mut dropped = 0;
    loop {
        while !leaves_padding(len, slot.usz) {
            let Some(next) = spare.get(dropped) else {
                return Ok(None);
            };
            len -= next.cost;
            dropped += 1;
        }
        checkpoint(cancel)?;
        let gone: HashSet<u32> = spare[..dropped].iter().map(|entry| entry.key).collect();
        let kept = PropFile {
            version: file.version,
            links: file.links.clone(),
            entries: file
                .entries
                .iter()
                .filter(|entry| !gone.contains(&entry.key_hash))
                .cloned()
                .collect(),
        };
        if fits_padded(&serialize_prop_file(&kept)?, slot) {
            return Ok(Some(Smaller {
                file: kept,
                dropped,
                game_needs: spare[..dropped].iter().any(|entry| entry.game_needs),
            }));
        }
        if dropped == spare.len() {
            return Ok(None);
        }
        let next = (dropped + spare.len().div_ceil(COMPRESSION_STEPS)).min(spare.len());
        len -= spare[dropped..next]
            .iter()
            .map(|entry| entry.cost)
            .sum::<usize>();
        dropped = next;
    }
}

struct Spare {
    key: u32,
    cost: usize,
    game_needs: bool,
}

fn unnamed_materials(
    file: &PropFile,
    named: &Names,
    game_named: &Names,
) -> Result<Vec<Spare>, WadError> {
    let mut referenced = HashSet::new();
    for entry in &file.entries {
        referenced.extend(reference_values(&entry.body)?);
        let (_, strings) = entry_references(&entry.body)?;
        referenced.extend(
            strings
                .iter()
                .filter_map(|text| std::str::from_utf8(text).ok())
                .map(prop_key_hash),
        );
    }
    let class = prop_key_hash(MATERIAL_CLASS);
    let mut spare: Vec<Spare> = file
        .entries
        .iter()
        .filter(|entry| {
            entry.class_hash == class
                && !named.contains_key(&entry.key_hash)
                && !referenced.contains(&entry.key_hash)
        })
        .map(|entry| Spare {
            key: entry.key_hash,
            cost: object_cost(entry.body.len()),
            game_needs: game_named.contains_key(&entry.key_hash),
        })
        .collect();
    spare.sort_by_key(|entry| (entry.game_needs, Reverse(entry.cost), entry.key));
    Ok(spare)
}

fn leaves_padding(len: usize, usz: usize) -> bool {
    len == usz || len + dummy_entry_cost(0) <= usz
}

fn fits_padded(bytes: &[u8], slot: &SlotSpec) -> bool {
    pad_prop_exact(bytes, slot.usz, DUMMY_INDEX_BASE).is_ok_and(|padded| fits(&padded, slot))
}

pub(super) fn fits(bytes: &[u8], slot: &SlotSpec) -> bool {
    slot.kind == CompressionType::Zstd
        && align_zstd_chunk(bytes, slot.csz, slot.usz, slot.checksum).is_ok()
}
