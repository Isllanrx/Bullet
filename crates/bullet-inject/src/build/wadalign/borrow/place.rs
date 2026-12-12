use super::super::plan::{ModEntry, Placement};
use super::pool::{BorrowSlot, CandidatePool};
use bullet_wad::CompressionType;
use bullet_wad::align::{AlignError, align_raw_chunk, align_zstd_chunk};
use bullet_wad::hash::wad_path_hash;
use std::collections::{BTreeMap, HashMap};

#[derive(Debug, Default)]
pub struct BorrowOutcome {
    pub placements: Vec<Placement>,
    pub redirects: HashMap<u64, String>,
    pub skipped: Vec<String>,
}

fn align_into_slot(slot: &BorrowSlot, data: &[u8]) -> Result<Vec<u8>, AlignError> {
    match slot.spec.kind {
        CompressionType::Zstd => {
            align_zstd_chunk(data, slot.spec.csz, slot.spec.usz, slot.spec.checksum)
        }
        CompressionType::Raw => align_raw_chunk(data, slot.spec.csz, slot.spec.checksum),
        other => Err(AlignError::UnsupportedKind(other as u8)),
    }
}

pub fn host_overflow(pool: &mut CandidatePool, entries: &[ModEntry]) -> BorrowOutcome {
    let mut outcome = BorrowOutcome::default();
    for entry in entries {
        let ext = entry.path.rsplit_once('.').map(|(_, ext)| ext);
        let Some(slot) = pool.take_host(&entry.data, ext) else {
            outcome.skipped.push(entry.path.clone());
            continue;
        };
        match align_into_slot(&slot, &entry.data) {
            Ok(chunk) => {
                outcome.placements.push(Placement {
                    wad_path: slot.wad_path.clone(),
                    data_offset: slot.data_offset,
                    checksum: slot.spec.checksum,
                    chunk,
                });
                outcome.redirects.insert(entry.hash, slot.path.clone());
            }
            Err(_) => outcome.skipped.push(entry.path.clone()),
        }
    }
    outcome
}

pub fn file_remap(redirects: &HashMap<u64, String>) -> BTreeMap<u64, u64> {
    redirects
        .iter()
        .map(|(hash, path)| (*hash, wad_path_hash(path)))
        .collect()
}

pub fn string_remap(
    redirects: &HashMap<u64, String>,
    original_paths: &HashMap<u64, String>,
) -> BTreeMap<Vec<u8>, Vec<u8>> {
    redirects
        .iter()
        .filter_map(|(hash, new_path)| {
            original_paths
                .get(hash)
                .map(|old_path| (old_path.as_bytes().to_vec(), new_path.as_bytes().to_vec()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::wadalign::host_index::HostSlot;
    use bullet_wad::align::SlotSpec;
    use bullet_wad::prop::repoint_file_refs;
    use std::path::PathBuf;

    fn pool_with(csz: usize, usz: usize, path: &str) -> CandidatePool {
        let mut hosts = crate::build::wadalign::host_index::HostIndex::new();
        hosts.insert(
            "Global".to_string(),
            vec![HostSlot {
                wad_path: PathBuf::from("Global.wad.client"),
                path_hash: 0x55,
                data_offset: 0x1000,
                spec: SlotSpec {
                    csz,
                    usz,
                    checksum: 0,
                    kind: CompressionType::Zstd,
                },
                shared: false,
            }],
        );
        let mut paths = HashMap::new();
        paths.insert(0x55u64, path.to_string());
        CandidatePool::from_index(&hosts, &paths)
    }

    #[test]
    fn host_overflow_places_and_records_redirect() {
        let mut pool = pool_with(16384, 262144, "data/host.tex");
        let entries = vec![ModEntry {
            path: "data/new.tex".to_string(),
            hash: 0xABCD,
            data: vec![3u8; 2048],
            compression: CompressionType::Zstd,
            uncompressed_size: 2048,
            checksum: 0,
        }];
        let outcome = host_overflow(&mut pool, &entries);
        assert_eq!(outcome.placements.len(), 1);
        assert_eq!(
            outcome.redirects.get(&0xABCD).map(String::as_str),
            Some("data/host.tex")
        );
        assert!(outcome.skipped.is_empty());
    }

    #[test]
    fn host_overflow_skips_when_no_slot_fits() {
        let mut pool = pool_with(64, 128, "data/host.tex");
        let entries = vec![ModEntry {
            path: "data/new.tex".to_string(),
            hash: 0xABCD,
            data: vec![3u8; 1_000_000],
            compression: CompressionType::Zstd,
            uncompressed_size: 1_000_000,
            checksum: 0,
        }];
        let outcome = host_overflow(&mut pool, &entries);
        assert!(outcome.placements.is_empty());
        assert_eq!(outcome.skipped, vec!["data/new.tex".to_string()]);
    }

    #[test]
    fn file_remap_hashes_target_paths() {
        let mut redirects = HashMap::new();
        redirects.insert(0x11u64, "data/host.tex".to_string());
        let remap = file_remap(&redirects);
        assert_eq!(remap.get(&0x11), Some(&wad_path_hash("data/host.tex")));
    }

    #[test]
    fn repoint_applies_borrow_file_redirect_in_place() {
        let original = 0x1111_1111_1111_1111u64;
        let mut body = Vec::new();
        body.extend_from_slice(&1u16.to_le_bytes());
        body.extend_from_slice(&0xAAAA_AAAAu32.to_le_bytes());
        body.push(18);
        body.extend_from_slice(&original.to_le_bytes());

        let mut redirects = HashMap::new();
        redirects.insert(original, "data/host.tex".to_string());
        let remap = file_remap(&redirects);
        let strings = BTreeMap::new();

        let rewritten = repoint_file_refs(&body, &remap, &strings)
            .expect("repoint")
            .expect("same length");
        let target = wad_path_hash("data/host.tex");
        assert_eq!(&rewritten[rewritten.len() - 8..], &target.to_le_bytes());
    }
}
