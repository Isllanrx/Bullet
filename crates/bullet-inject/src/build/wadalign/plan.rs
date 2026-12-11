use super::host_index::{HostIndex, HostSlot};
use crate::error::InjectError;
use bullet_wad::align::{AlignError, align_raw_chunk, align_zstd_chunk};
use bullet_wad::wad::CompressionType;
use std::collections::HashSet;
use std::path::PathBuf;
use tracing::{debug, warn};

#[derive(Debug)]
pub struct ModEntry {
    pub path: String,
    pub hash: u64,
    pub data: Vec<u8>,
}

#[derive(Debug)]
pub struct Placement {
    pub wad_path: PathBuf,
    pub data_offset: u64,
    pub checksum: u64,
    pub chunk: Vec<u8>,
}

fn align_into(slot: &HostSlot, data: &[u8]) -> Result<Vec<u8>, AlignError> {
    match slot.spec.kind {
        CompressionType::Zstd => {
            align_zstd_chunk(data, slot.spec.csz, slot.spec.usz, slot.spec.checksum)
        }
        CompressionType::Raw => align_raw_chunk(data, slot.spec.csz, slot.spec.checksum),
        other => Err(AlignError::UnsupportedKind(other as u8)),
    }
}

pub fn compute(hosts: &HostIndex, entries: Vec<ModEntry>) -> Result<Vec<Placement>, InjectError> {
    let mut by_hash: std::collections::HashMap<u64, Vec<&HostSlot>> =
        std::collections::HashMap::new();
    for slots in hosts.values() {
        for slot in slots {
            by_hash.entry(slot.path_hash).or_default().push(slot);
        }
    }
    for candidates in by_hash.values_mut() {
        candidates.sort_by_key(|s| (s.shared, std::cmp::Reverse(s.spec.csz)));
    }

    let mut used: HashSet<(PathBuf, u64)> = HashSet::new();
    let mut placements = Vec::with_capacity(entries.len());

    for entry in &entries {
        let Some(candidates) = by_hash.get(&entry.hash) else {
            warn!(path = %entry.path, "No own slot for mod entry; skipped (needs borrow + hash dictionary)");
            continue;
        };
        let mut placed = false;
        for slot in candidates {
            let key = (slot.wad_path.clone(), slot.data_offset);
            if used.contains(&key) {
                continue;
            }
            match align_into(slot, &entry.data) {
                Ok(chunk) => {
                    used.insert(key);
                    debug!(
                        path = %entry.path,
                        wad = %slot.wad_path.display(),
                        slot_hash = format!("{:016x}", slot.path_hash),
                        csz = slot.spec.csz,
                        "Mod entry placed in its own slot"
                    );
                    placements.push(Placement {
                        wad_path: slot.wad_path.clone(),
                        data_offset: slot.data_offset,
                        checksum: slot.spec.checksum,
                        chunk,
                    });
                    placed = true;
                    break;
                }
                Err(e) => {
                    debug!(path = %entry.path, error = %e, "Own slot cannot host entry; trying next");
                }
            }
        }
        if !placed {
            warn!(
                path = %entry.path,
                bytes = entry.data.len(),
                "Mod entry does not fit its own slot; skipped this session (borrow not available)"
            );
        }
    }

    Ok(placements)
}
