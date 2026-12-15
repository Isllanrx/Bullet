use super::constructions::{SolveError, prefix_budget, solve_xxh3_64_suffix};
use crate::wad::{CompressionType, WadFile};
use std::collections::HashMap;
use std::io::Write;
use std::sync::{Mutex, OnceLock};
use xxhash_rust::xxh3::xxh3_64;

pub const SKIP_MAGIC: u32 = 0x184D_2A50;
pub const SKIPPABLE_HEADER: usize = 8;

const ZSTD_LEVELS: [i32; 6] = [3, 6, 9, 14, 19, 22];
const ZSTD_LEVELS_LARGE: [i32; 2] = [3, 9];
const ZSTD_LDM_FALLBACKS: [(i32, u32); 4] = [(17, 25), (19, 23), (19, 25), (22, 23)];
const LARGE_PAYLOAD_BYTES: usize = 4 * 1024 * 1024;
const HEAVY_SKIN_PAYLOAD_BYTES: usize = 512 * 1024;
const HIGH_RATIO_LDM_FACTOR: usize = 6;
const MAX_LARGE_CACHE: usize = 16;
const RAW_HEADROOM: usize = 2048;
const MIN_SLOT_CSZ: usize = 241;

type LargeCacheKey = (usize, usize, u64, u64);
type LargeCacheEntry = (LargeCacheKey, Vec<u8>);

static LARGE_CHUNK_CACHE: OnceLock<Mutex<Vec<LargeCacheEntry>>> = OnceLock::new();
static LARGE_CACHE_DIR: OnceLock<std::path::PathBuf> = OnceLock::new();

pub fn set_large_chunk_cache_dir(dir: &std::path::Path) {
    let path = dir.join("wad_chunks_v1");
    let _ = std::fs::create_dir_all(&path); // ignore-ok: disk chunk cache is optional
    let _ = LARGE_CACHE_DIR.set(path); // ignore-ok: first caller sets process-wide cache dir
}

fn disk_cache_path(key: LargeCacheKey) -> Option<std::path::PathBuf> {
    let dir = LARGE_CACHE_DIR.get()?;
    Some(dir.join(format!(
        "{}_{}_{:016x}_{:016x}.zst",
        key.0, key.1, key.2, key.3
    )))
}

fn load_disk_cached(key: LargeCacheKey, csz: usize, checksum: u64) -> Option<Vec<u8>> {
    let bytes = std::fs::read(disk_cache_path(key)?).ok()?;
    (bytes.len() == csz && xxh3_64(&bytes) == checksum).then_some(bytes)
}

fn save_disk_cached(key: LargeCacheKey, bytes: &[u8]) {
    let Some(path) = disk_cache_path(key) else {
        return;
    };
    let tmp = path.with_extension("tmp");
    if std::fs::write(&tmp, bytes).is_ok() {
        let _ = std::fs::rename(&tmp, &path); // ignore-ok: best-effort atomic chunk cache write
    }
}

fn large_cache() -> &'static Mutex<Vec<LargeCacheEntry>> {
    LARGE_CHUNK_CACHE.get_or_init(|| Mutex::new(Vec::new()))
}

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

fn compress_mt(payload: &[u8], level: i32) -> Result<Vec<u8>, AlignError> {
    let mut encoder = zstd::stream::Encoder::new(Vec::new(), level).map_err(AlignError::Zstd)?;
    let workers = std::thread::available_parallelism()
        .map(|n| n.get().clamp(1, 16) as u32)
        .unwrap_or(4);
    let _ = encoder.multithread(workers); // ignore-ok: single-threaded zstd fallback if multithread unavailable
    encoder
        .set_pledged_src_size(Some(payload.len() as u64))
        .map_err(AlignError::Zstd)?;
    encoder.write_all(payload).map_err(AlignError::Zstd)?;
    encoder.finish().map_err(AlignError::Zstd)
}

fn compress_ldm(payload: &[u8], level: i32, window_log: u32) -> Result<Vec<u8>, AlignError> {
    let mut encoder = zstd::stream::Encoder::new(Vec::new(), level).map_err(AlignError::Zstd)?;
    let workers = std::thread::available_parallelism()
        .map(|n| n.get().clamp(1, 16) as u32)
        .unwrap_or(4);
    let _ = encoder.multithread(workers); // ignore-ok: single-threaded zstd fallback if multithread unavailable
    encoder
        .set_pledged_src_size(Some(payload.len() as u64))
        .map_err(AlignError::Zstd)?;
    encoder
        .long_distance_matching(true)
        .map_err(AlignError::Zstd)?;
    encoder.window_log(window_log).map_err(AlignError::Zstd)?;
    encoder.write_all(payload).map_err(AlignError::Zstd)?;
    encoder.finish().map_err(AlignError::Zstd)
}

#[must_use = "the aligned chunk must be written into the slot"]
pub fn align_zstd_chunk(
    payload: &[u8],
    csz: usize,
    usz: usize,
    checksum: u64,
) -> Result<Vec<u8>, AlignError> {
    if payload.len() > usz {
        return Err(AlignError::UncompressedTooLarge {
            payload: payload.len(),
            usz,
        });
    }
    let is_large = payload.len() > LARGE_PAYLOAD_BYTES;
    let large_key = is_large.then(|| (csz, usz, checksum, xxh3_64(payload)));
    if let Some(key) = large_key {
        if let Ok(guard) = large_cache().lock()
            && let Some((_, cached)) = guard.iter().find(|(k, _)| *k == key)
        {
            return Ok(cached.clone());
        }
        if let Some(disk_hit) = load_disk_cached(key, csz, checksum) {
            if let Ok(mut guard) = large_cache().lock() {
                if guard.len() >= MAX_LARGE_CACHE {
                    guard.remove(0);
                }
                guard.push((key, disk_hit.clone()));
            }
            return Ok(disk_hit);
        }
    }
    let budget = prefix_budget(csz);
    let mut frame = None;
    let mut smallest = usize::MAX;
    let levels: &[i32] = if is_large {
        &ZSTD_LEVELS_LARGE
    } else {
        &ZSTD_LEVELS
    };
    let skip_to_ldm = is_large && payload.len() >= budget.saturating_mul(HIGH_RATIO_LDM_FACTOR);
    let mut skip_mid_levels = false;
    if !skip_to_ldm {
        for (idx, &level) in levels.iter().enumerate() {
            if skip_mid_levels && level < 14 {
                continue;
            }
            let candidate = if is_large {
                compress_mt(payload, level)?
            } else {
                zstd::bulk::compress(payload, level).map_err(AlignError::Zstd)?
            };
            smallest = smallest.min(candidate.len());
            if candidate.len() + SKIPPABLE_HEADER <= budget {
                frame = Some(candidate);
                break;
            }
            if is_large && idx == 0 && candidate.len() > budget.saturating_add(budget / 6) {
                break;
            }
            if !is_large
                && idx == 0
                && payload.len() >= HEAVY_SKIN_PAYLOAD_BYTES
                && candidate.len() > budget.saturating_add(budget / 10)
            {
                skip_mid_levels = true;
            }
        }
    }
    if frame.is_none() && is_large {
        for &(level, window_log) in &ZSTD_LDM_FALLBACKS {
            let candidate = compress_ldm(payload, level, window_log)?;
            smallest = smallest.min(candidate.len());
            if candidate.len() + SKIPPABLE_HEADER <= budget {
                frame = Some(candidate);
                break;
            }
        }
    }
    let frame = frame.ok_or(AlignError::PayloadTooLarge {
        compressed: smallest + SKIPPABLE_HEADER,
        budget,
        csz,
    })?;

    let mut prefix = frame;
    let skip_len = csz - prefix.len() - 8;
    prefix.extend_from_slice(&SKIP_MAGIC.to_le_bytes());
    prefix.extend_from_slice(&(skip_len as u32).to_le_bytes());
    let filler = vec![0u8; csz - prefix.len()];

    let aligned =
        solve_xxh3_64_suffix(&prefix, csz, checksum, &filler).map_err(AlignError::Solve)?;
    verify(&aligned, checksum, payload)?;
    if let Some(key) = large_key {
        save_disk_cached(key, &aligned);
        if let Ok(mut guard) = large_cache().lock() {
            if guard.len() >= MAX_LARGE_CACHE {
                guard.remove(0);
            }
            guard.push((key, aligned.clone()));
        }
    }
    Ok(aligned)
}

#[must_use = "the aligned chunk must be written into the slot"]
pub fn align_zstd_compressed(
    compressed: &[u8],
    csz: usize,
    checksum: u64,
) -> Result<Vec<u8>, AlignError> {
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

    let aligned =
        solve_xxh3_64_suffix(&prefix, csz, checksum, &filler).map_err(AlignError::Solve)?;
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
    if data.len() + RAW_HEADROOM > csz {
        return Err(AlignError::RawTooLarge {
            data: data.len(),
            csz,
        });
    }
    let filler = vec![0u8; csz - data.len()];
    let aligned = solve_xxh3_64_suffix(data, csz, checksum, &filler).map_err(AlignError::Solve)?;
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
