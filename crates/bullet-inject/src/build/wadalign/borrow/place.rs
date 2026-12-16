use super::super::plan::{ModEntry, Placement};
use super::banks::{BankDonor, BankKind, bank_kind};
use super::pool::{BorrowSlot, CandidatePool, HostNeed};
use bullet_wad::CompressionType;
use bullet_wad::align::{
    AlignError, align_bnk_raw, align_bnk_zstd, align_raw_chunk, align_zstd_chunk, bank_stem,
    is_bnk, raw_slot_takes,
};
use bullet_wad::hash::content_checksum;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use tracing::{debug, trace};

const TEX_SIGNATURE: &[u8; 4] = b"TEX\0";
const DDS_SIGNATURE: &[u8; 4] = b"DDS ";
const WPK_SIGNATURE: &[u8; 4] = b"r3d2";
const MAX_SLOT_TRIES: usize = 16;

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

const SKN_MAGIC: [u8; 4] = [0x33, 0x22, 0x11, 0x00];
const SKL_MAGIC: [u8; 4] = [0x74, 0x27, 0x00, 0x00];

fn is_mesh_payload(payload: &[u8]) -> bool {
    matches!(payload.get(..4), Some(magic) if magic == SKN_MAGIC || magic == SKL_MAGIC)
}

fn is_texture_payload(payload: &[u8]) -> bool {
    payload.starts_with(TEX_SIGNATURE) || payload.starts_with(DDS_SIGNATURE)
}

fn align_into_slot(
    slot: &BorrowSlot,
    payload: &[u8],
    dummy_index: u32,
) -> Result<Vec<u8>, AlignError> {
    if is_mesh_payload(payload) && payload.len() > slot.spec.usz {
        return Err(AlignError::UncompressedTooLarge {
            payload: payload.len(),
            usz: slot.spec.usz,
        });
    }
    match slot.spec.kind {
        CompressionType::Zstd => {
            let padded = super::super::plan::pad_to_slot(payload, slot.spec.usz, dummy_index)
                .ok_or(AlignError::UncompressedTooLarge {
                    payload: payload.len(),
                    usz: slot.spec.usz,
                })?;
            align_zstd_chunk(&padded, slot.spec.csz, slot.spec.usz, slot.spec.checksum)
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

fn align_bank_donor(donor: &BankDonor, payload: &[u8]) -> Result<Vec<u8>, AlignError> {
    match donor.spec.kind {
        CompressionType::Zstd => align_bnk_zstd(
            payload,
            Some(&donor.path),
            donor.spec.csz,
            donor.spec.usz,
            donor.spec.checksum,
        ),
        CompressionType::Raw => align_bnk_raw(
            payload,
            Some(&donor.path),
            donor.spec.csz,
            donor.spec.checksum,
        ),
        other => Err(AlignError::UnsupportedKind(other as u8)),
    }
}

fn is_wpk_payload(path: &str, payload: &[u8]) -> bool {
    payload.starts_with(WPK_SIGNATURE) || path.to_ascii_lowercase().ends_with(".wpk")
}

fn align_wpk_donor(donor: &BankDonor, payload: &[u8]) -> Result<Vec<u8>, AlignError> {
    match donor.spec.kind {
        CompressionType::Raw => align_raw_chunk(payload, donor.spec.csz, donor.spec.checksum),
        CompressionType::Zstd => {
            align_zstd_chunk(payload, donor.spec.csz, donor.spec.usz, donor.spec.checksum)
        }
        other => Err(AlignError::UnsupportedKind(other as u8)),
    }
}

fn host_wpk(pool: &mut CandidatePool, path: &str, payload: &[u8]) -> Option<(BankDonor, Vec<u8>)> {
    let prefer_stem = (!path.is_empty()).then(|| bank_stem(path));
    let mut rejected = Vec::new();
    let mut hosted = None;
    for _ in 0..MAX_SLOT_TRIES {
        let Some(donor) = pool.take_bank(BankKind::Wpk, payload.len(), prefer_stem) else {
            break;
        };
        match align_wpk_donor(&donor, payload) {
            Ok(chunk) => {
                hosted = Some((donor, chunk));
                break;
            }
            Err(e) => {
                debug!(
                    donor = %donor.path,
                    error = %e,
                    "Borrowed WPK slot does not take the payload; trying the next"
                );
                rejected.push(donor);
            }
        }
    }
    for donor in rejected {
        pool.release_bank(donor);
    }
    hosted
}

fn host_bank(pool: &mut CandidatePool, path: &str, payload: &[u8]) -> Option<(BankDonor, Vec<u8>)> {
    let kind = if path.is_empty() {
        BankKind::Events
    } else {
        bank_kind(path)
    };
    let prefer_stem = (!path.is_empty()).then(|| bank_stem(path));
    let mut rejected = Vec::new();
    let mut hosted = None;
    for _ in 0..MAX_SLOT_TRIES {
        let Some(donor) = pool.take_bank(kind, payload.len(), prefer_stem) else {
            break;
        };
        match align_bank_donor(&donor, payload) {
            Ok(chunk) => {
                hosted = Some((donor, chunk));
                break;
            }
            Err(e) => {
                debug!(
                    donor = %donor.path,
                    error = %e,
                    "Borrowed bank slot does not take the payload; trying the next"
                );
                rejected.push(donor);
            }
        }
    }
    for donor in rejected {
        pool.release_bank(donor);
    }
    hosted
}

fn hostable_payload(raw: &[u8]) -> Option<Vec<u8>> {
    if raw.starts_with(TEX_SIGNATURE) {
        return bullet_wad::tex_to_dds(raw).ok();
    }
    Some(raw.to_vec())
}

pub fn host_overflow(
    pool: &mut CandidatePool,
    entries: &[&ModEntry],
    cancel: &AtomicBool,
) -> BorrowOutcome {
    let mut outcome = BorrowOutcome::default();
    let mut by_content: HashMap<(u64, usize), BorrowTarget> = HashMap::new();
    for (index, entry) in entries.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let label = || {
            if entry.path.is_empty() {
                format!("{:016x}", entry.hash)
            } else {
                entry.path.clone()
            }
        };
        let wad = entry.game_wad.as_deref();
        if wad.is_none_or(|w| !links_borrowed_files(w)) {
            outcome.skipped.push(label());
            continue;
        }
        let Some(raw) = entry.payload() else {
            outcome.skipped.push(label());
            continue;
        };
        if is_bnk(&raw) || is_wpk_payload(&entry.path, &raw) {
            let hosted = if is_bnk(&raw) {
                host_bank(pool, &entry.path, &raw)
            } else {
                host_wpk(pool, &entry.path, &raw)
            };
            match hosted {
                Some((donor, chunk)) => {
                    outcome.placements.push((
                        entry.hash,
                        Placement {
                            wad_path: donor.wad_path,
                            data_offset: donor.data_offset,
                            checksum: donor.spec.checksum,
                            chunk,
                        },
                    ));
                    outcome.redirects.insert(
                        entry.hash,
                        BorrowTarget {
                            path_hash: donor.path_hash,
                            path: Some(donor.path),
                        },
                    );
                }
                None => outcome.skipped.push(label()),
            }
            continue;
        }
        let content_key = (content_checksum(&raw), raw.len());
        if let Some(existing) = by_content.get(&content_key) {
            outcome.redirects.insert(entry.hash, existing.clone());
            continue;
        }
        let Some(payload) = hostable_payload(&raw) else {
            outcome.skipped.push(label());
            continue;
        };
        let dummy_index = bullet_wad::prop::DUMMY_INDEX_BASE.wrapping_add(
            u32::try_from(index)
                .unwrap_or(0)
                .wrapping_mul(bullet_wad::prop::DUMMY_INDEX_STRIDE),
        );
        let hosted =
            host_payload(pool, extension(&entry.path), &payload, dummy_index).or_else(|| {
                if !is_texture_payload(&raw) {
                    return None;
                }
                for (smaller, w, h) in bullet_wad::smaller_textures(&raw) {
                    if let Some(placed) = host_payload(pool, Some("dds"), &smaller, dummy_index) {
                        debug!(
                            path = %label(),
                            width = w,
                            height = h,
                            "Oversized texture hosted at lower mipmap resolution"
                        );
                        return Some(placed);
                    }
                }
                None
            });
        match hosted {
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
                let target = BorrowTarget {
                    path_hash: slot.path_hash,
                    path: slot.path.clone(),
                };
                by_content.insert(content_key, target.clone());
                outcome.redirects.insert(entry.hash, target);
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

fn extension(path: &str) -> Option<&str> {
    path.rsplit_once('.').map(|(_, ext)| ext)
}

pub(super) fn host_payload(
    pool: &mut CandidatePool,
    ext: Option<&str>,
    payload: &[u8],
    dummy_index: u32,
) -> Option<(BorrowSlot, Vec<u8>)> {
    let need = HostNeed {
        wad: None,
        payload_len: payload.len(),
        prefer_ext: ext,
    };
    let mut rejected = Vec::new();
    let mut hosted = None;
    let mut tries = 0u64;
    for _ in 0..MAX_SLOT_TRIES {
        let taken = if is_mesh_payload(payload) {
            pool.take_host_big(&need)
        } else {
            pool.take_host(&need)
        };
        let Some(slot) = taken else {
            break;
        };
        tries += 1;
        match align_into_slot(&slot, payload, dummy_index) {
            Ok(chunk) => {
                hosted = Some((slot, chunk));
                break;
            }
            Err(e) => {
                trace!(error = %e, "Borrowed slot does not take the payload; trying the next");
                rejected.push(slot);
            }
        }
    }
    crate::build::wadalign::stats::record(|s| {
        s.slot_tries += tries;
        s.slot_rejects += rejected.len() as u64;
    });
    for slot in rejected {
        pool.release(slot);
    }
    hosted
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
            Some((
                old_path.to_ascii_lowercase().into_bytes(),
                new_path.as_bytes().to_vec(),
            ))
        })
        .collect()
}

#[cfg(test)]
#[path = "place_tests/mod.rs"]
mod tests;
