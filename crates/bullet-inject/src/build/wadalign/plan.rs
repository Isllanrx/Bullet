pub use super::host_index::{is_map_wad_path, map_copy_slots};

use super::host_index::{GameArchives, HostIndex, HostSlot};
use crate::error::InjectError;
use bullet_wad::align::{
    AlignError, align_bnk_raw, align_bnk_zstd, align_raw_chunk, align_zstd_chunk, is_bnk,
    raw_slot_takes,
};
use bullet_wad::prop::{DUMMY_INDEX_BASE, DUMMY_INDEX_STRIDE, is_prop, pad_prop_exact};
use bullet_wad::wad::CompressionType;
use bullet_wad::{bgra_tex_as_dxt5, opaque_bc3_as_bc1, smaller_textures};
use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use tracing::{debug, trace};

#[derive(Debug, Clone)]
pub struct ModEntry {
    pub path: String,
    pub hash: u64,
    pub game_wad: Option<PathBuf>,
    pub data: Vec<u8>,
    pub compression: CompressionType,
    pub uncompressed_size: usize,
    pub checksum: u64,
}

impl ModEntry {
    pub fn payload(&self) -> Option<Vec<u8>> {
        match self.compression {
            CompressionType::Raw => Some(self.data.clone()),
            CompressionType::Zstd | CompressionType::ZstdChunked => {
                super::stats::decode_payload(&self.data)
            }
            _ => None,
        }
    }
}

#[derive(Debug)]
pub struct Placement {
    pub wad_path: PathBuf,
    pub data_offset: u64,
    pub checksum: u64,
    pub chunk: Vec<u8>,
}

#[derive(Debug, Default)]
pub struct PlanOutcome {
    pub placements: Vec<Placement>,
    pub overflow: Vec<usize>,
    pub satisfied: usize,
    pub used: HashSet<(PathBuf, u64)>,
    pub placed_entries: HashSet<u64>,
}

pub fn pad_to_slot(payload: &[u8], usz: usize, dummy_index: u32) -> Option<Vec<u8>> {
    if payload.len() > usz {
        return None;
    }
    if is_prop(payload) {
        return pad_prop_exact(payload, usz, dummy_index).ok();
    }
    let mut padded = payload.to_vec();
    padded.resize(usz, 0);
    Some(padded)
}

pub fn dummy_index(nth: usize) -> u32 {
    DUMMY_INDEX_BASE.wrapping_add(
        u32::try_from(nth)
            .unwrap_or(0)
            .wrapping_mul(DUMMY_INDEX_STRIDE),
    )
}

fn read_slot_head(slot: &HostSlot) -> Option<[u8; 12]> {
    if slot.spec.kind != CompressionType::Zstd {
        return None;
    }
    super::stats::record(|s| s.slot_head_reads += 1);
    let decoded = match read_slot_bytes(slot) {
        Ok(decoded) => decoded,
        Err(e) => {
            if super::stats::failed(super::stats::Failure::SlotHead) {
                debug!(wad = %slot.wad_path.display(), offset = slot.data_offset, error = %e, "Game slot head not readable; the texture keeps its own format");
            }
            return None;
        }
    };
    decoded.get(..12)?.try_into().ok()
}

fn read_slot_bytes(slot: &HostSlot) -> std::io::Result<Vec<u8>> {
    let mut file = std::fs::File::open(&slot.wad_path)?;
    file.seek(SeekFrom::Start(slot.data_offset))?;
    let mut compressed = vec![0u8; slot.spec.csz];
    file.read_exact(&mut compressed)?;
    zstd::decode_all(&compressed[..])
}

fn try_dxt5_for_slot(slot: &HostSlot, payload: &[u8]) -> Option<Vec<u8>> {
    if !payload.starts_with(b"TEX\0") || payload.len() <= slot.spec.usz {
        return None;
    }
    let src = bullet_wad::tex_info(payload)?;
    if src.format != 20 || src.has_mipmaps {
        return None;
    }
    let head = read_slot_head(slot)?;
    let dst = bullet_wad::tex_info(&head)?;
    if dst.format != 12 || dst.has_mipmaps || dst.width != src.width || dst.height != src.height {
        return None;
    }
    let mut converted = bgra_tex_as_dxt5(payload)?;
    if converted.len() != slot.spec.usz || converted.len() < 12 {
        return None;
    }
    converted[..12].copy_from_slice(&head);
    Some(converted)
}

pub fn align_payload_into(
    slot: &HostSlot,
    payload: &[u8],
    index: usize,
    allow_downscale: bool,
) -> Result<Vec<u8>, AlignError> {
    let dummy_index = dummy_index(index);
    if is_bnk(payload) {
        return match slot.spec.kind {
            CompressionType::Zstd => align_bnk_zstd(
                payload,
                None,
                slot.spec.csz,
                slot.spec.usz,
                slot.spec.checksum,
            ),
            CompressionType::Raw => align_bnk_raw(payload, None, slot.spec.csz, slot.spec.checksum),
            other => Err(AlignError::UnsupportedKind(other as u8)),
        };
    }
    match slot.spec.kind {
        CompressionType::Zstd => {
            if let Some(dxt5) = try_dxt5_for_slot(slot, payload) {
                if let Ok(chunk) =
                    align_zstd_chunk(&dxt5, slot.spec.csz, slot.spec.usz, slot.spec.checksum)
                {
                    return Ok(chunk);
                }
            }
            let fit = |bytes: &[u8]| {
                let padded = pad_to_slot(bytes, slot.spec.usz, dummy_index).ok_or(
                    AlignError::UncompressedTooLarge {
                        payload: bytes.len(),
                        usz: slot.spec.usz,
                    },
                )?;
                align_zstd_chunk(&padded, slot.spec.csz, slot.spec.usz, slot.spec.checksum)
            };
            let first = fit(payload);
            if first.is_ok() {
                return first;
            }
            if let Some(Ok(chunk)) = opaque_bc3_as_bc1(payload).map(|bc1| fit(&bc1)) {
                return Ok(chunk);
            }
            if !allow_downscale {
                return first;
            }
            smaller_textures(payload)
                .iter()
                .find_map(|(smaller, _, _)| fit(smaller).ok())
                .map_or(first, Ok)
        }
        CompressionType::Raw => {
            if !raw_slot_takes(payload, slot.spec.usz) {
                return Err(AlignError::RawTooLarge {
                    data: payload.len(),
                    csz: slot.spec.csz,
                });
            }
            align_raw_chunk(payload, slot.spec.csz, slot.spec.checksum)
        }
        other => Err(AlignError::UnsupportedKind(other as u8)),
    }
}

fn shared_all_alike(hosts: &HostIndex, entries: &[ModEntry]) -> HashSet<(PathBuf, u64)> {
    let mut by_slot: HashMap<(PathBuf, u64), Vec<u64>> = HashMap::new();
    for slots in hosts.values() {
        for slot in slots {
            if slot.shared && slot.spec.kind == CompressionType::Zstd {
                by_slot
                    .entry((slot.wad_path.clone(), slot.data_offset))
                    .or_default()
                    .push(slot.path_hash);
            }
        }
    }
    if by_slot.is_empty() {
        return HashSet::new();
    }
    let mut payloads: HashMap<(Option<&Path>, u64), Vec<u8>> = HashMap::new();
    let mut any_payload: HashMap<u64, Vec<u8>> = HashMap::new();
    for entry in entries {
        if let Some(bytes) = entry.payload() {
            payloads.insert((entry.game_wad.as_deref(), entry.hash), bytes.clone());
            any_payload.entry(entry.hash).or_insert(bytes);
        }
    }
    let mut allowed = HashSet::new();
    for (key, hashes) in by_slot {
        let mut first: Option<&Vec<u8>> = None;
        let mut all_match = true;
        for hash in &hashes {
            let found = payloads
                .get(&(Some(key.0.as_path()), *hash))
                .or_else(|| any_payload.get(hash));
            match (first, found) {
                (None, Some(bytes)) => first = Some(bytes),
                (Some(prev), Some(bytes)) if prev == bytes => {}
                _ => {
                    all_match = false;
                    break;
                }
            }
        }
        if all_match && first.is_some() {
            allowed.insert(key);
        }
    }
    allowed
}

#[derive(Default)]
struct SharedSlots {
    allowed: HashSet<(PathBuf, u64)>,
    written: HashSet<(PathBuf, u64)>,
}

pub fn place_own_slot(
    hosts: &HostIndex,
    entry: &ModEntry,
    index: usize,
    used: &mut HashSet<(PathBuf, u64)>,
    allow_downscale: bool,
) -> Option<Vec<Placement>> {
    let slots = hosts.values().flatten();
    let own = slots.filter(|slot| slot.path_hash == entry.hash).collect();
    let mut shared = SharedSlots::default();
    place_in(hosts, own, entry, index, used, &mut shared, allow_downscale)
}

fn place_in(
    hosts: &HostIndex,
    mut candidates: Vec<&HostSlot>,
    entry: &ModEntry,
    index: usize,
    used: &mut HashSet<(PathBuf, u64)>,
    shared: &mut SharedSlots,
    allow_downscale: bool,
) -> Option<Vec<Placement>> {
    candidates.sort_by_key(|s| {
        let wrong_wad = entry.game_wad.as_deref().is_some_and(|w| s.wad_path != w);
        let order = (std::cmp::Reverse(s.spec.csz), &s.wad_path, s.data_offset);
        (wrong_wad, s.shared, order)
    });
    let payload = entry.payload()?;
    let is_bin = is_prop(&payload);
    let mut refused = Vec::new();
    for slot in candidates {
        let key = (slot.wad_path.clone(), slot.data_offset);
        if slot.shared {
            if !shared.allowed.contains(&key) {
                continue;
            }
            if shared.written.contains(&key) {
                return Some(Vec::new());
            }
        } else if used.contains(&key) {
            continue;
        }
        if refused.contains(&slot.spec) {
            continue;
        }
        if let Some(chunk) =
            super::stats::aligned(align_payload_into(slot, &payload, index, allow_downscale))
        {
            used.insert(key.clone());
            if slot.shared {
                shared.written.insert(key);
            }
            let mut placed = vec![slot.placement(chunk)];
            if is_bin {
                for map_slot in map_copy_slots(hosts, entry.hash, &slot.wad_path, used) {
                    let map_chunk = super::stats::aligned(align_payload_into(
                        map_slot,
                        &payload,
                        index,
                        allow_downscale,
                    ));
                    super::stats::map_copy(entry, &map_slot.wad_path, map_chunk.is_some());
                    if let Some(chunk) = map_chunk {
                        used.insert(map_slot.key());
                        placed.push(map_slot.placement(chunk));
                    }
                }
            }
            return Some(placed);
        }
        refused.push(slot.spec);
    }
    None
}

pub fn compute(
    hosts: &HostIndex,
    entries: &[ModEntry],
    cancel: &AtomicBool,
) -> Result<PlanOutcome, InjectError> {
    let mut by_hash: HashMap<u64, Vec<&HostSlot>> = HashMap::new();
    for slots in hosts.values() {
        for slot in slots {
            by_hash.entry(slot.path_hash).or_default().push(slot);
        }
    }
    let mut shared = SharedSlots {
        allowed: shared_all_alike(hosts, entries),
        ..SharedSlots::default()
    };
    let mut out = PlanOutcome::default();
    let empty: Vec<&HostSlot> = Vec::new();
    let mut archives = GameArchives::default();

    for (index, entry) in entries.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err(InjectError::Cancelled);
        }
        let candidates = by_hash.get(&entry.hash).unwrap_or(&empty);
        let same = |slot: &&HostSlot| entry.checksum == slot.spec.checksum;
        let in_every_copy = !candidates.is_empty() && candidates.iter().all(same);
        if in_every_copy || candidates.iter().any(|slot| !slot.shared && same(slot)) {
            trace!(
                path = %entry.path,
                slot_hash = format!("{:016x}", entry.hash),
                "Mod entry identical to the game file; nothing to write"
            );
            out.satisfied += 1;
            out.placed_entries.insert(entry.hash);
            continue;
        }
        let started = std::time::Instant::now();
        let before = bullet_wad::align::peek_align_stats();
        let placed = place_in(
            hosts,
            candidates.clone(),
            entry,
            index,
            &mut out.used,
            &mut shared,
            false,
        );
        super::stats::own_cost(entry, before, started.elapsed());
        if let Some(placements) = placed {
            out.placements.extend(placements);
            out.placed_entries.insert(entry.hash);
        } else if archives.holds_unindexed_copy(entry) {
            out.satisfied += 1;
            out.placed_entries.insert(entry.hash);
        } else {
            trace!(
                hash = format!("{:016x}", entry.hash),
                bytes = entry.data.len(),
                own_slots = candidates.len(),
                "Mod entry offered to the borrow pool"
            );
            out.overflow.push(index);
        }
    }

    Ok(out)
}

#[cfg(test)]
#[path = "plan_tests/mod.rs"]
mod tests;
