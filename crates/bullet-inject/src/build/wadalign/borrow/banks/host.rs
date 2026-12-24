use super::super::pool::CandidatePool;
use super::{BankDonor, BankKind, bank_kind};
use bullet_wad::CompressionType;
use bullet_wad::align::{
    AlignError, align_bnk_raw, align_bnk_zstd, align_raw_chunk, align_zstd_chunk, bank_stem, is_bnk,
};
use tracing::debug;

const WPK_SIGNATURE: &[u8; 8] = b"r3d2\x01\0\0\0";
const WPK_EXTENSION: &str = ".wpk";
const MAX_SLOT_TRIES: usize = 16;

fn is_wpk(path: &str, payload: &[u8]) -> bool {
    payload.starts_with(WPK_SIGNATURE) || path.to_ascii_lowercase().ends_with(WPK_EXTENSION)
}

#[must_use]
pub fn is_bank(path: &str, payload: &[u8]) -> bool {
    is_bnk(payload) || is_wpk(path, payload)
}

fn aligned(donor: &BankDonor, payload: &[u8]) -> Result<Vec<u8>, AlignError> {
    let spec = donor.spec;
    let name = Some(donor.path.as_str());
    match (is_bnk(payload), spec.kind) {
        (true, CompressionType::Zstd) => {
            align_bnk_zstd(payload, name, spec.csz, spec.usz, spec.checksum)
        }
        (true, CompressionType::Raw) => align_bnk_raw(payload, name, spec.csz, spec.checksum),
        (false, CompressionType::Zstd) => {
            align_zstd_chunk(payload, spec.csz, spec.usz, spec.checksum)
        }
        (false, CompressionType::Raw) => align_raw_chunk(payload, spec.csz, spec.checksum),
        (_, other) => Err(AlignError::UnsupportedKind(other as u8)),
    }
}

pub fn host_bank(
    pool: &mut CandidatePool,
    path: &str,
    payload: &[u8],
) -> Option<(BankDonor, Vec<u8>)> {
    let kind = if !is_bnk(payload) {
        BankKind::Wpk
    } else if path.is_empty() {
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
        match aligned(&donor, payload) {
            Ok(chunk) => {
                pool.settle_in(&donor.wad_path);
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
