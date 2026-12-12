use super::host_index::{HostIndex, HostSlot};
use crate::error::InjectError;
use bullet_wad::align::{AlignError, align_raw_chunk, align_zstd_compressed};
use bullet_wad::wad::CompressionType;
use std::collections::HashSet;
use std::path::PathBuf;
use tracing::{debug, warn};

#[derive(Debug)]
pub struct ModEntry {
    pub path: String,
    pub hash: u64,
    pub data: Vec<u8>,
    pub compression: CompressionType,
    pub uncompressed_size: usize,
    pub checksum: u64,
}

#[derive(Debug)]
pub struct Placement {
    pub wad_path: PathBuf,
    pub data_offset: u64,
    pub checksum: u64,
    pub chunk: Vec<u8>,
}

fn align_into(slot: &HostSlot, entry: &ModEntry) -> Result<Vec<u8>, AlignError> {
    match (slot.spec.kind, entry.compression) {
        (CompressionType::Zstd, CompressionType::Zstd) => {
            align_zstd_compressed(&entry.data, slot.spec.csz, slot.spec.checksum)
        }
        (CompressionType::Raw, CompressionType::Raw) => {
            align_raw_chunk(&entry.data, slot.spec.csz, slot.spec.checksum)
        }
        (other, _) => Err(AlignError::UnsupportedKind(other as u8)),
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
        let mut satisfied = false;
        for slot in candidates {
            if entry.checksum == slot.spec.checksum {
                debug!(
                    path = %entry.path,
                    slot_hash = format!("{:016x}", slot.path_hash),
                    "Mod entry identical to the game file; nothing to write"
                );
                satisfied = true;
                break;
            }
            let key = (slot.wad_path.clone(), slot.data_offset);
            if used.contains(&key) {
                continue;
            }
            match align_into(slot, entry) {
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
        if !placed && !satisfied {
            warn!(
                path = %entry.path,
                bytes = entry.data.len(),
                "Mod entry does not fit its own slot; skipped this session (borrow not available)"
            );
        }
    }

    Ok(placements)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bullet_wad::align::SlotSpec;
    use xxhash_rust::xxh3::xxh3_64;

    fn slot(hash: u64, csz: usize, checksum: u64, kind: CompressionType) -> HostSlot {
        HostSlot {
            wad_path: PathBuf::from("Game.wad.client"),
            path_hash: hash,
            data_offset: 4096,
            spec: SlotSpec {
                csz,
                usz: csz,
                checksum,
                kind,
            },
            shared: false,
        }
    }

    fn index(slot: HostSlot) -> HostIndex {
        let mut idx = HostIndex::new();
        idx.insert("Game.wad.client".to_string(), vec![slot]);
        idx
    }

    #[test]
    fn identical_checksum_is_skipped_without_placement() {
        let checksum = 0xABCD_1234_5678_9999;
        let hosts = index(slot(0x42, 8192, checksum, CompressionType::Zstd));
        let entry = ModEntry {
            path: "x.bin".to_string(),
            hash: 0x42,
            data: vec![1, 2, 3],
            compression: CompressionType::Zstd,
            uncompressed_size: 3,
            checksum,
        };
        let placements = compute(&hosts, vec![entry]).expect("compute");
        assert!(
            placements.is_empty(),
            "an entry identical to the game file emits no placement"
        );
    }

    #[test]
    fn smaller_compressed_chunk_is_hosted_own_slot_without_recompression() {
        let payload: Vec<u8> = (0..4000u32)
            .map(|i| (i.wrapping_mul(2654435761) >> 24) as u8)
            .collect();
        let compressed = zstd::bulk::compress(&payload, 3).expect("zstd");
        let csz = 8192usize;
        let slot_checksum = 0x0011_2233_4455_6677;
        let hosts = index(slot(0x7, csz, slot_checksum, CompressionType::Zstd));
        let entry = ModEntry {
            path: "mod.bin".to_string(),
            hash: 0x7,
            data: compressed.clone(),
            compression: CompressionType::Zstd,
            uncompressed_size: payload.len(),
            checksum: xxh3_64(&compressed),
        };
        let placements = compute(&hosts, vec![entry]).expect("compute");
        assert_eq!(
            placements.len(),
            1,
            "smaller compressed chunk must be hosted"
        );
        let placement = &placements[0];
        assert_eq!(placement.chunk.len(), csz, "chunk fills the slot exactly");
        assert_eq!(
            xxh3_64(&placement.chunk),
            slot_checksum,
            "aligned chunk keeps the slot checksum"
        );
        assert_eq!(
            &placement.chunk[..compressed.len()],
            &compressed[..],
            "original compressed bytes stay at the front (no recompression)"
        );
    }
}
