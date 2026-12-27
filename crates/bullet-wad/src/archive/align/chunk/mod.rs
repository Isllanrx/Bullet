mod cache;
mod fit;
mod stats;
#[cfg(test)]
mod tests;

pub use cache::{rearm_cache_warnings, set_large_chunk_cache_dir};
pub use stats::{AlignStats, peek_align_stats, take_align_stats};

use super::constructions::{SolveError, prefix_budget, solve_xxh3_64_suffix};
use crate::wad::{CompressionType, WadFile};
use cache::Hit;
use std::collections::HashMap;
use std::time::Instant;
use xxhash_rust::xxh3::xxh3_64;

pub const SKIP_MAGIC: u32 = 0x184D_2A50;
pub const SKIPPABLE_HEADER: usize = 8;

const RAW_HEADROOM: usize = 2048;
pub const MIN_SLOT_CSZ: usize = 241;

#[derive(Debug)]
pub enum AlignError {
    UncompressedTooLarge {
        payload: usize,
        usz: usize,
    },
    PayloadTooLarge {
        compressed: usize,
        budget: usize,
        csz: usize,
    },
    RawTooLarge {
        data: usize,
        csz: usize,
    },
    HashMismatch {
        got: u64,
        want: u64,
    },
    DecodeMismatch,
    UnsupportedKind(u8),
    InvalidBank(&'static str),
    Zstd(std::io::Error),
    Solve(SolveError),
}

impl std::fmt::Display for AlignError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UncompressedTooLarge { payload, usz } => {
                write!(
                    f,
                    "payload decompresses to {payload} bytes, slot holds {usz}"
                )
            }
            Self::PayloadTooLarge {
                compressed,
                budget,
                csz,
            } => write!(
                f,
                "compressed payload ({compressed} B + 8) exceeds slot budget {budget} B (csz {csz})"
            ),
            Self::RawTooLarge { data, csz } => {
                write!(
                    f,
                    "{data} B leave no room in an uncompressed slot of {csz} B"
                )
            }
            Self::HashMismatch { got, want } => {
                write!(
                    f,
                    "aligned chunk xxh3_64 {got:#018x} does not match slot checksum {want:#018x}"
                )
            }
            Self::DecodeMismatch => write!(f, "aligned chunk does not decompress to the payload"),
            Self::UnsupportedKind(kind) => {
                write!(
                    f,
                    "slot compression kind {kind} cannot host an aligned chunk"
                )
            }
            Self::InvalidBank(reason) => write!(f, "invalid Wwise sound bank: {reason}"),
            Self::Zstd(e) => write!(f, "zstd error: {e}"),
            Self::Solve(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for AlignError {}

#[must_use = "the aligned chunk must be written into the slot"]
pub fn align_zstd_chunk(
    payload: &[u8],
    csz: usize,
    usz: usize,
    checksum: u64,
) -> Result<Vec<u8>, AlignError> {
    align_zstd(payload, csz, usz, checksum, None)
}

#[must_use = "the aligned chunk must be written into the slot"]
pub fn align_zstd_chunk_from(
    level: i32,
    payload: &[u8],
    csz: usize,
    usz: usize,
    checksum: u64,
) -> Result<Vec<u8>, AlignError> {
    align_zstd(payload, csz, usz, checksum, Some(level))
}

pub fn zstd_frame_len(payload: &[u8], level: i32) -> Result<usize, AlignError> {
    fit::frame_len(payload, level)
}

fn align_zstd(
    payload: &[u8],
    csz: usize,
    usz: usize,
    checksum: u64,
    known_level: Option<i32>,
) -> Result<Vec<u8>, AlignError> {
    stats::record(|s| s.calls += 1);
    if payload.len() > usz {
        return Err(AlignError::UncompressedTooLarge {
            payload: payload.len(),
            usz,
        });
    }
    let name = cache::chunk_name(csz, usz, checksum, xxh3_64(payload));
    let accept = |bytes: &[u8]| bytes.len() == csz && verify(bytes, checksum, payload).is_ok();
    if let Some((hit, kind)) = cache::chunks().get(&name, csz, accept) {
        stats::record(|s| match kind {
            Hit::Memory => s.mem_hits += 1,
            Hit::Disk => s.disk_hits += 1,
        });
        return Ok(hit);
    }
    stats::record(|s| s.misses += 1);
    let mut prefix = fit::fit_frame(payload, csz, usz, checksum, known_level)?;
    let skip_len = csz - prefix.len() - SKIPPABLE_HEADER;
    prefix.extend_from_slice(&SKIP_MAGIC.to_le_bytes());
    prefix.extend_from_slice(&(skip_len as u32).to_le_bytes());
    let filler = vec![0u8; csz - prefix.len()];

    let aligned = solve_timed(&prefix, csz, checksum, &filler)?;
    let started = Instant::now();
    let verified = verify(&aligned, checksum, payload);
    stats::record(|s| s.verify += started.elapsed());
    verified?;
    cache::chunks().put(&name, &aligned);
    Ok(aligned)
}

fn solve_timed(
    prefix: &[u8],
    csz: usize,
    checksum: u64,
    filler: &[u8],
) -> Result<Vec<u8>, AlignError> {
    let started = Instant::now();
    let solved = solve_xxh3_64_suffix(prefix, csz, checksum, filler).map_err(AlignError::Solve);
    stats::record(|s| s.solve += started.elapsed());
    solved
}

#[must_use = "the aligned chunk must be written into the slot"]
pub fn align_zstd_compressed(
    compressed: &[u8],
    csz: usize,
    checksum: u64,
) -> Result<Vec<u8>, AlignError> {
    stats::record(|s| s.calls += 1);
    let budget = prefix_budget(csz);
    if compressed.len() + SKIPPABLE_HEADER > budget {
        return Err(AlignError::PayloadTooLarge {
            compressed: compressed.len() + SKIPPABLE_HEADER,
            budget,
            csz,
        });
    }
    let mut prefix = compressed.to_vec();
    let skip_len = csz - prefix.len() - SKIPPABLE_HEADER;
    prefix.extend_from_slice(&SKIP_MAGIC.to_le_bytes());
    prefix.extend_from_slice(&(skip_len as u32).to_le_bytes());
    let filler = vec![0u8; csz - prefix.len()];

    let aligned = solve_timed(&prefix, csz, checksum, &filler)?;
    let got = xxh3_64(&aligned);
    if got != checksum {
        return Err(AlignError::HashMismatch {
            got,
            want: checksum,
        });
    }
    if &aligned[..compressed.len()] != compressed {
        return Err(AlignError::DecodeMismatch);
    }
    Ok(aligned)
}

#[must_use = "the aligned chunk must be written into the slot"]
pub fn align_raw_chunk(data: &[u8], csz: usize, checksum: u64) -> Result<Vec<u8>, AlignError> {
    stats::record(|s| s.calls += 1);
    if data.len() + RAW_HEADROOM > csz {
        return Err(AlignError::RawTooLarge {
            data: data.len(),
            csz,
        });
    }
    let filler = vec![0u8; csz - data.len()];
    let aligned = solve_timed(data, csz, checksum, &filler)?;
    let got = xxh3_64(&aligned);
    if got != checksum {
        return Err(AlignError::HashMismatch {
            got,
            want: checksum,
        });
    }
    if &aligned[..data.len()] != data {
        return Err(AlignError::DecodeMismatch);
    }
    Ok(aligned)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SlotSpec {
    pub csz: usize,
    pub usz: usize,
    pub checksum: u64,
    pub kind: CompressionType,
}

impl SlotSpec {
    #[must_use]
    pub fn budget(&self) -> usize {
        prefix_budget(self.csz)
    }

    #[must_use]
    pub fn can_host_zstd(&self, uncompressed_len: usize) -> bool {
        self.kind == CompressionType::Zstd
            && uncompressed_len <= self.usz
            && self.budget() > SKIPPABLE_HEADER
    }

    #[must_use]
    pub fn can_host_raw(&self, data_len: usize) -> bool {
        self.kind == CompressionType::Raw
            && self.usz == self.csz
            && data_len + RAW_HEADROOM <= self.csz
    }
}

#[derive(Debug, Clone)]
pub struct GameSlot {
    pub path_hash: u64,
    pub data_offset: u64,
    pub spec: SlotSpec,
    pub shared: bool,
}

#[must_use]
pub fn slots_from_wad(wad: &WadFile) -> Vec<GameSlot> {
    let mut offset_counts: HashMap<usize, u32> = HashMap::new();
    for entry in wad.toc() {
        *offset_counts.entry(entry.offset).or_default() += 1;
    }
    let mut slots: Vec<GameSlot> = wad
        .toc()
        .filter(|e| e.subchunk_count == 0 && e.compressed_size >= MIN_SLOT_CSZ)
        .filter(|e| matches!(e.compression, CompressionType::Zstd | CompressionType::Raw))
        .map(|e| GameSlot {
            path_hash: e.path_hash,
            data_offset: e.offset as u64,
            spec: SlotSpec {
                csz: e.compressed_size,
                usz: e.uncompressed_size,
                checksum: e.checksum,
                kind: e.compression,
            },
            shared: offset_counts.get(&e.offset).copied().unwrap_or(0) > 1,
        })
        .collect();
    slots.sort_by_key(|s| std::cmp::Reverse(s.spec.budget()));
    slots
}

fn verify(aligned: &[u8], checksum: u64, payload: &[u8]) -> Result<(), AlignError> {
    let got = xxh3_64(aligned);
    if got != checksum {
        return Err(AlignError::HashMismatch {
            got,
            want: checksum,
        });
    }
    match zstd::decode_all(aligned) {
        Ok(decoded) if decoded == payload => Ok(()),
        Ok(_) => Err(AlignError::DecodeMismatch),
        Err(e) => Err(AlignError::Zstd(e)),
    }
}
