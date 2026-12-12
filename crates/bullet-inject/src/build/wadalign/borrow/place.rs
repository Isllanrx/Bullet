use super::super::plan::{ModEntry, Placement};
use super::pool::{BorrowSlot, CandidatePool, HostNeed};
use bullet_wad::align::{AlignError, align_zstd_chunk};
use bullet_wad::prop::is_prop;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use tracing::{debug, warn};

const TEX_SIGNATURE: &[u8; 4] = b"TEX\0";

const MAX_SLOT_TRIES: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BorrowTarget {
    pub path_hash: u64,
    pub path: Option<String>,
}

pub type Redirects = HashMap<u64, BorrowTarget>;

#[derive(Debug, Default)]
pub struct BorrowOutcome {
    pub placements: Vec<(u64, Placement)>,
    pub redirects: Redirects,
    pub skipped: Vec<String>,
}

#[must_use]
pub fn links_borrowed_files(wad: &Path) -> bool {
    !wad.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.to_ascii_lowercase().starts_with("ui."))
}

fn align_into_slot(
    slot: &BorrowSlot,
    payload: &[u8],
    dummy_index: u32,
) -> Result<Vec<u8>, AlignError> {
    let padded = super::super::plan::pad_to_slot(payload, slot.spec.usz, dummy_index).ok_or(
        AlignError::UncompressedTooLarge {
            payload: payload.len(),
            usz: slot.spec.usz,
        },
    )?;
    align_zstd_chunk(&padded, slot.spec.csz, slot.spec.usz, slot.spec.checksum)
}

fn hostable_payload(entry: &ModEntry) -> Option<Vec<u8>> {
    let payload = entry.payload()?;
    if payload.starts_with(TEX_SIGNATURE) {
        return bullet_wad::tex_to_dds(&payload).ok();
    }
    Some(payload)
}

pub fn host_overflow(pool: &mut CandidatePool, entries: &[&ModEntry]) -> BorrowOutcome {
    let mut outcome = BorrowOutcome::default();
    for (index, entry) in entries.iter().enumerate() {
        let label = || {
            if entry.path.is_empty() {
                format!("{:016x}", entry.hash)
            } else {
                entry.path.clone()
            }
        };
        let wad = entry.game_wad.as_deref();
        if wad.is_none_or(|w| !links_borrowed_files(w)) || entry.path.is_empty() {
            outcome.skipped.push(label());
            continue;
        }
        let Some(payload) = hostable_payload(entry) else {
            outcome.skipped.push(label());
            continue;
        };
        if is_prop(&payload) {
            outcome.skipped.push(label());
            continue;
        }
        let dummy_index = bullet_wad::prop::DUMMY_INDEX_BASE.wrapping_add(
            u32::try_from(index)
                .unwrap_or(0)
                .wrapping_mul(bullet_wad::prop::DUMMY_INDEX_STRIDE),
        );
        match host_payload(pool, entry, &payload, dummy_index) {
            Some((slot, chunk)) => {
                outcome.placements.push((
                    entry.hash,
                    Placement {
                        wad_path: slot.wad_path.clone(),
                        data_offset: slot.data_offset,
                        checksum: slot.spec.checksum,
                        chunk,
                    },
                ));
                outcome.redirects.insert(
                    entry.hash,
                    BorrowTarget {
                        path_hash: slot.path_hash,
                        path: slot.path.clone(),
                    },
                );
            }
            None => outcome.skipped.push(label()),
        }
    }
    debug!(
        borrowed = outcome.placements.len(),
        skipped = outcome.skipped.len(),
        "Borrow pool hosted the entries that do not fit their own slot"
    );
    outcome
}

fn host_payload(
    pool: &mut CandidatePool,
    entry: &ModEntry,
    payload: &[u8],
    dummy_index: u32,
) -> Option<(BorrowSlot, Vec<u8>)> {
    let ext = entry.path.rsplit_once('.').map(|(_, ext)| ext);
    let need = HostNeed {
        wad: None,
        payload_len: payload.len(),
        prefer_ext: ext,
    };
    let mut rejected = Vec::new();
    let mut hosted = None;
    for _ in 0..MAX_SLOT_TRIES {
        let Some(slot) = pool.take_host(&need) else {
            break;
        };
        match align_into_slot(&slot, payload, dummy_index) {
            Ok(chunk) => {
                hosted = Some((slot, chunk));
                break;
            }
            Err(e) => {
                debug!(error = %e, "Borrowed slot does not take the payload; trying the next");
                rejected.push(slot);
            }
        }
    }
    for slot in rejected {
        pool.release(slot);
    }
    hosted
}

pub fn warn_unplaced(skipped: &[String]) {
    if let Some(first) = skipped.first() {
        warn!(
            entries = skipped.len(),
            first = %first,
            "Entries left out: no borrowed slot holds them, or they are a BIN or an interface file"
        );
    }
}

pub fn file_remap(redirects: &Redirects) -> BTreeMap<u64, u64> {
    redirects
        .iter()
        .map(|(hash, target)| (*hash, target.path_hash))
        .collect()
}

pub fn string_remap(
    redirects: &Redirects,
    original_paths: &HashMap<u64, String>,
) -> BTreeMap<Vec<u8>, Vec<u8>> {
    redirects
        .iter()
        .filter_map(|(hash, target)| {
            let old_path = original_paths.get(hash)?;
            let new_path = target.path.as_deref()?;
            if new_path.len() != old_path.len() {
                return None;
            }
            Some((old_path.as_bytes().to_vec(), new_path.as_bytes().to_vec()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::wadalign::host_index::HostSlot;
    use bullet_wad::align::SlotSpec;
    use bullet_wad::hash::wad_path_hash;
    use bullet_wad::prop::repoint_file_refs;
    use bullet_wad::wad::CompressionType;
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
        CandidatePool::from_index(
            &hosts,
            &paths,
            &HashMap::from([(0x55u64, path.to_string())]),
        )
    }

    fn entry(path: &str, hash: u64, payload: &[u8], wad: Option<&str>) -> ModEntry {
        ModEntry {
            path: path.to_string(),
            hash,
            game_wad: wad.map(PathBuf::from),
            data: zstd::bulk::compress(payload, 3).expect("zstd"),
            compression: CompressionType::Zstd,
            uncompressed_size: payload.len(),
            checksum: 0,
        }
    }

    #[test]
    fn host_overflow_places_and_records_redirect() {
        let mut pool = pool_with(16384, 262144, "data/host.tex");
        let entries = [entry(
            "data/new.tex",
            0xABCD,
            &[3u8; 2048],
            Some("Champions/Ahri.wad.client"),
        )];
        let outcome = host_overflow(&mut pool, &entries.iter().collect::<Vec<_>>());
        assert_eq!(outcome.placements.len(), 1);
        assert_eq!(
            outcome.redirects.get(&0xABCD),
            Some(&BorrowTarget {
                path_hash: 0x55,
                path: Some("data/host.tex".to_string()),
            })
        );
        assert!(outcome.skipped.is_empty());
    }

    #[test]
    fn a_borrowed_chunk_decompresses_to_the_slot_size_and_starts_with_the_payload() {
        let mut pool = pool_with(16384, 262144, "data/host.tex");
        let payload = vec![0x41u8; 2048];
        let entries = [entry(
            "data/new.dds",
            0x1,
            &payload,
            Some("Champions/Ahri.wad.client"),
        )];
        let outcome = host_overflow(&mut pool, &entries.iter().collect::<Vec<_>>());
        let chunk = &outcome.placements[0].1.chunk;
        let decoded = zstd::decode_all(&chunk[..]).expect("decode");
        assert_eq!(decoded.len(), 262144, "the slot's own uncompressed size");
        assert_eq!(&decoded[..payload.len()], &payload[..]);
    }

    #[test]
    fn host_overflow_skips_when_no_slot_fits() {
        let mut pool = pool_with(64, 128, "data/host.tex");
        let entries = [entry(
            "data/new.tex",
            0xABCD,
            &[3u8; 1_000_000],
            Some("Champions/Ahri.wad.client"),
        )];
        let outcome = host_overflow(&mut pool, &entries.iter().collect::<Vec<_>>());
        assert!(outcome.placements.is_empty());
        assert_eq!(outcome.skipped, vec!["data/new.tex".to_string()]);
    }

    #[test]
    fn a_bin_is_never_path_redirected() {
        let mut pool = pool_with(16384, 262144, "data/host.tex");
        let mut payload = b"PROP".to_vec();
        payload.extend_from_slice(&[0u8; 512]);
        let entries = [entry(
            "data/new.bin",
            0x2,
            &payload,
            Some("Champions/Ahri.wad.client"),
        )];
        let outcome = host_overflow(&mut pool, &entries.iter().collect::<Vec<_>>());
        assert!(outcome.placements.is_empty());
        assert!(outcome.redirects.is_empty());
        assert_eq!(outcome.skipped, vec!["data/new.bin".to_string()]);
    }

    #[test]
    fn an_interface_wad_never_borrows() {
        let mut pool = pool_with(16384, 262144, "data/host.tex");
        let entries = [entry(
            "data/cursor.dds",
            0x3,
            &[7u8; 2048],
            Some("UI.wad.client"),
        )];
        let outcome = host_overflow(&mut pool, &entries.iter().collect::<Vec<_>>());
        assert!(outcome.placements.is_empty());
        assert_eq!(outcome.skipped, vec!["data/cursor.dds".to_string()]);
    }

    #[test]
    fn links_borrowed_files_only_refuses_the_interface() {
        assert!(!links_borrowed_files(Path::new("UI.wad.client")));
        assert!(!links_borrowed_files(Path::new("ui.fr_FR.wad.client")));
        assert!(links_borrowed_files(Path::new(
            "Champions/Aatrox.wad.client"
        )));
        assert!(links_borrowed_files(Path::new("Map11.wad.client")));
    }

    fn target(path: &str) -> BorrowTarget {
        BorrowTarget {
            path_hash: wad_path_hash(path),
            path: Some(path.to_string()),
        }
    }

    #[test]
    fn file_remap_points_at_the_donor_slot_hash() {
        let mut redirects = Redirects::new();
        redirects.insert(0x11u64, target("data/host.tex"));
        let remap = file_remap(&redirects);
        assert_eq!(remap.get(&0x11), Some(&wad_path_hash("data/host.tex")));
    }

    #[test]
    fn file_remap_works_for_a_donor_whose_path_text_is_unknown() {
        let mut redirects = Redirects::new();
        redirects.insert(
            0x11u64,
            BorrowTarget {
                path_hash: 0xDEAD,
                path: None,
            },
        );
        assert_eq!(file_remap(&redirects).get(&0x11), Some(&0xDEADu64));
    }

    #[test]
    fn string_remap_only_takes_a_donor_path_of_the_same_length() {
        let mut redirects = Redirects::new();
        redirects.insert(0x11u64, target("data/host.tex"));
        redirects.insert(0x22u64, target("data/much_longer_host.tex"));
        let mut original = HashMap::new();
        original.insert(0x11u64, "data/mine.tex".to_string());
        original.insert(0x22u64, "data/mine2.tex".to_string());
        let remap = string_remap(&redirects, &original);
        assert_eq!(remap.len(), 1);
        assert_eq!(
            remap.get(b"data/mine.tex".as_slice()),
            Some(&b"data/host.tex".to_vec())
        );
    }

    #[test]
    fn repoint_applies_borrow_file_redirect_in_place() {
        let original = 0x1111_1111_1111_1111u64;
        let mut body = Vec::new();
        body.extend_from_slice(&1u16.to_le_bytes());
        body.extend_from_slice(&0xAAAA_AAAAu32.to_le_bytes());
        body.push(18);
        body.extend_from_slice(&original.to_le_bytes());

        let mut redirects = Redirects::new();
        redirects.insert(original, target("data/host.tex"));
        let remap = file_remap(&redirects);
        let strings = BTreeMap::new();

        let rewritten = repoint_file_refs(&body, &remap, &strings)
            .expect("repoint")
            .expect("same length");
        let target_hash = wad_path_hash("data/host.tex");
        assert_eq!(
            &rewritten[rewritten.len() - 8..],
            &target_hash.to_le_bytes()
        );
    }
}
