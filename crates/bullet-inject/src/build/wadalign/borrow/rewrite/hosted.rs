use super::super::assign::{Hosted, Item, host_items};
use super::super::pool::CandidatePool;
use crate::build::wadalign::host_index::{HostIndex, HostSlot};
use crate::build::wadalign::plan::{ModEntry, Placement, dummy_index, map_copy_slots, pad_to_slot};
use crate::build::wadalign::stats;
use bullet_wad::align::align_zstd_chunk;
use bullet_wad::hash::{content_checksum, wad_path_hash};
use bullet_wad::prop::{
    PropEntry, PropFile, object_cost, parse_prop_file, serialize_prop_file, split_prop,
};
use bullet_wad::wad::CompressionType;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use tracing::debug;

const MAX_PARTS: usize = 8;
const MAX_LINK_TRIES: usize = 4;
const FIRST_PART_DUMMY: usize = 0x8000;
const MAP_BIN_COUNT: u32 = 100;

const fn fnv1a(name: &[u8]) -> u32 {
    let mut hash: u32 = 0x811c_9dc5;
    let mut at = 0;
    while at < name.len() {
        hash ^= name[at].to_ascii_lowercase() as u32;
        hash = hash.wrapping_mul(0x0100_0193);
        at += 1;
    }
    hash
}

pub(super) const VFX_CLASS: u32 = fnv1a(b"VfxSystemDefinitionData");
const KEEP_IN_PLACE: [u32; 2] = [fnv1a(b"MapSkin"), fnv1a(b"GameModeMapData")];

type PieceKey = (u64, usize);
type Taken = Vec<(PieceKey, Hosted)>;

#[derive(Debug)]
pub struct HostedBin {
    pub own: Vec<Placement>,
    pub own_keys: Vec<(PathBuf, u64)>,
    pub parts: Vec<Placement>,
}

pub struct BinHoster<'a> {
    hosts: &'a HostIndex,
    cancel: &'a AtomicBool,
    next_dummy: usize,
    hosted: HashMap<PieceKey, String>,
}

impl<'a> BinHoster<'a> {
    #[must_use]
    pub fn new(hosts: &'a HostIndex, cancel: &'a AtomicBool) -> Self {
        Self {
            hosts,
            cancel,
            next_dummy: FIRST_PART_DUMMY,
            hosted: HashMap::new(),
        }
    }

    pub fn host(
        &mut self,
        pool: &mut CandidatePool,
        entry: &ModEntry,
        used: &HashSet<(PathBuf, u64)>,
    ) -> Option<HostedBin> {
        let payload = entry.payload()?;
        let file = parse_prop_file(&payload).ok()?;
        let whole = !is_map_bin(entry.hash);
        for slot in own_slots(self.hosts, entry, used) {
            for moved in move_plans(&file, slot.spec.usz, whole) {
                if let Some((own_chunk, stub_bytes, parts)) =
                    self.host_objects(pool, slot, &file, &moved)
                {
                    let mut own = vec![slot.placement(own_chunk)];
                    let mut own_keys = vec![slot.key()];
                    for map_slot in map_copy_slots(self.hosts, entry.hash, &slot.wad_path, used) {
                        let dummy = self.dummy();
                        let map_chunk = fit_own(map_slot, &stub_bytes, dummy);
                        stats::map_copy(entry, &map_slot.wad_path, map_chunk.is_some());
                        if let Some(chunk) = map_chunk {
                            own_keys.push(map_slot.key());
                            own.push(map_slot.placement(chunk));
                        }
                    }
                    debug!(
                        hash = format!("{:016x}", entry.hash),
                        moved = moved.len(),
                        kept = file.entries.len() - moved.len(),
                        parts = parts.len(),
                        copies = own.len(),
                        "A BIN too large for its slot keeps part of its objects there and links the rest"
                    );
                    let mut placed = Vec::with_capacity(parts.len());
                    for (key, (borrowed, chunk)) in parts {
                        placed.push(borrowed.placement(chunk));
                        if let Some(path) = borrowed.path {
                            self.hosted.insert(key, path);
                        }
                    }
                    return Some(HostedBin {
                        own,
                        own_keys,
                        parts: placed,
                    });
                }
            }
        }
        None
    }

    fn dummy(&mut self) -> u32 {
        let nth = self.next_dummy;
        self.next_dummy += 1;
        dummy_index(nth)
    }

    fn host_objects(
        &mut self,
        pool: &mut CandidatePool,
        slot: &HostSlot,
        file: &PropFile,
        moved: &[usize],
    ) -> Option<(Vec<u8>, Vec<u8>, Taken)> {
        let moved_set: HashSet<usize> = moved.iter().copied().collect();
        let part_bin = serialize_prop_file(&PropFile {
            version: file.version,
            links: file.links.clone(),
            entries: moved.iter().map(|&i| file.entries[i].clone()).collect(),
        })
        .ok()?;
        let keep: Vec<PropEntry> = file
            .entries
            .iter()
            .enumerate()
            .filter(|(i, _)| !moved_set.contains(i))
            .map(|(_, object)| object.clone())
            .collect();
        let tries = if keep.is_empty() { MAX_LINK_TRIES } else { 1 };
        for parts in 1..=MAX_PARTS.min(moved.len()) {
            let pieces = split_prop(&part_bin, parts).ok()?;
            let mut refused = Taken::new();
            let mut fitted = None;
            let mut hosted_once = false;
            for _ in 0..tries {
                let Some((links, taken)) = self.host_pieces(pool, &pieces) else {
                    break;
                };
                hosted_once = true;
                let stub = serialize_prop_file(&PropFile {
                    version: file.version,
                    links,
                    entries: keep.clone(),
                })
                .ok();
                let dummy = self.dummy();
                if let Some(stub_bytes) = stub
                    && let Some(own) = fit_own(slot, &stub_bytes, dummy)
                {
                    fitted = Some((own, stub_bytes, taken));
                    break;
                }
                let same_links_again = taken.is_empty();
                refused.extend(taken);
                if same_links_again {
                    break;
                }
            }
            release_all(pool, refused);
            if hosted_once {
                return fitted;
            }
        }
        None
    }

    fn host_pieces(
        &mut self,
        pool: &mut CandidatePool,
        pieces: &[Vec<u8>],
    ) -> Option<(Vec<String>, Taken)> {
        let keys: Vec<PieceKey> = pieces
            .iter()
            .map(|piece| (content_checksum(piece), piece.len()))
            .collect();
        let missing: Vec<usize> = (0..pieces.len())
            .filter(|&nth| !self.hosted.contains_key(&keys[nth]))
            .collect();
        let items: Vec<Item<'_>> = missing
            .iter()
            .map(|&nth| Item {
                payload: &pieces[nth],
                ext: Some("bin"),
                dummy_index: self.dummy(),
            })
            .collect();
        let hosted = host_items(pool, &items, self.cancel);
        let taken: Taken = missing
            .iter()
            .zip(hosted)
            .filter_map(|(&nth, hosted)| Some((keys[nth], hosted.ok()?)))
            .collect();
        let new_paths: HashMap<PieceKey, &str> = taken
            .iter()
            .filter_map(|(key, (slot, _))| Some((*key, slot.path.as_deref()?)))
            .collect();
        let links: Option<Vec<String>> = keys
            .iter()
            .map(|key| {
                let known = self.hosted.get(key).map(String::as_str);
                known
                    .or_else(|| new_paths.get(key).copied())
                    .map(str::to_owned)
            })
            .collect();
        match links {
            Some(links) => Some((links, taken)),
            None => {
                release_all(pool, taken);
                None
            }
        }
    }
}

fn release_all(pool: &mut CandidatePool, taken: Taken) {
    for (_, (slot, _)) in taken {
        pool.release(slot);
    }
}

fn fit_own(slot: &HostSlot, payload: &[u8], dummy: u32) -> Option<Vec<u8>> {
    let padded = pad_to_slot(payload, slot.spec.usz, dummy)?;
    align_zstd_chunk(&padded, slot.spec.csz, slot.spec.usz, slot.spec.checksum).ok()
}

fn is_map_bin(hash: u64) -> bool {
    (0..MAP_BIN_COUNT)
        .any(|n| wad_path_hash(&format!("data/maps/shipping/map{n}/map{n}.bin")) == hash)
}

fn own_slots<'h>(
    hosts: &'h HostIndex,
    entry: &ModEntry,
    used: &HashSet<(PathBuf, u64)>,
) -> Vec<&'h HostSlot> {
    let mut slots: Vec<&HostSlot> = hosts
        .values()
        .flatten()
        .filter(|slot| {
            slot.path_hash == entry.hash
                && slot.spec.kind == CompressionType::Zstd
                && !slot.shared
                && !used.contains(&(slot.wad_path.clone(), slot.data_offset))
        })
        .collect();
    slots.sort_by_key(|slot| {
        let wrong_wad = entry
            .game_wad
            .as_deref()
            .is_some_and(|w| slot.wad_path != w);
        (
            wrong_wad,
            Reverse(slot.spec.csz),
            &slot.wad_path,
            slot.data_offset,
        )
    });
    slots
}

pub(super) fn move_plans(file: &PropFile, usz: usize, whole: bool) -> Vec<Vec<usize>> {
    let movable: Vec<usize> = (0..file.entries.len())
        .filter(|&i| !KEEP_IN_PLACE.contains(&file.entries[i].class_hash))
        .collect();
    let mut plans: Vec<Vec<usize>> = Vec::new();
    let vfx: Vec<usize> = movable
        .iter()
        .copied()
        .filter(|&i| file.entries[i].class_hash == VFX_CLASS)
        .collect();
    if !vfx.is_empty() {
        plans.push(vfx);
    }
    let total: usize = file
        .entries
        .iter()
        .map(|object| object_cost(object.body.len()))
        .sum();
    let budget = usz / 5 * 4;
    let mut by_size = movable;
    by_size.sort_by_key(|&i| Reverse(file.entries[i].body.len()));
    let mut moved = Vec::new();
    let mut size = 0usize;
    for i in by_size {
        if total.saturating_sub(size) <= budget && !moved.is_empty() {
            break;
        }
        moved.push(i);
        size += object_cost(file.entries[i].body.len());
    }
    moved.sort_unstable();
    if !moved.is_empty() && !plans.contains(&moved) {
        plans.push(moved);
    }
    let all: Vec<usize> = (0..file.entries.len()).collect();
    if whole && !all.is_empty() && !plans.contains(&all) {
        plans.push(all);
    }
    plans
}

#[cfg(test)]
#[path = "hosted_tests.rs"]
mod tests;
