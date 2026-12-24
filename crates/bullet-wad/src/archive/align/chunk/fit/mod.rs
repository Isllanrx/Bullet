#[cfg(test)]
mod tests;
mod warm;

pub(super) use warm::load_warm_levels;

use super::stats;
use super::{AlignError, SKIPPABLE_HEADER};
use crate::align::constructions::prefix_budget;
use std::io::Write;
use std::time::Instant;
use warm::{SlotKey, remember_warm, warm_attempt};

const ZSTD_LEVELS: [i32; 6] = [3, 6, 9, 14, 19, 22];
const ZSTD_LEVELS_LARGE: [i32; 2] = [3, 9];
const ZSTD_LDM_FALLBACKS: [(i32, u32); 4] = [(17, 25), (19, 23), (19, 25), (22, 23)];
const LARGE_PAYLOAD_BYTES: usize = 4 * 1024 * 1024;
const HEAVY_SKIN_PAYLOAD_BYTES: usize = 512 * 1024;
const HIGH_RATIO_LDM_FACTOR: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Attempt {
    pub level: i32,
    pub window_log: u32,
}

fn compress_stream(payload: &[u8], attempt: Attempt) -> Result<Vec<u8>, AlignError> {
    let mut encoder =
        zstd::stream::Encoder::new(Vec::new(), attempt.level).map_err(AlignError::Zstd)?;
    let workers = std::thread::available_parallelism()
        .map(|n| n.get().clamp(1, 16) as u32)
        .unwrap_or(4);
    let _ = encoder.multithread(workers); // ignore-ok: single-threaded zstd fallback if multithread unavailable
    encoder
        .set_pledged_src_size(Some(payload.len() as u64))
        .map_err(AlignError::Zstd)?;
    if attempt.window_log > 0 {
        encoder
            .long_distance_matching(true)
            .map_err(AlignError::Zstd)?;
        encoder
            .window_log(attempt.window_log)
            .map_err(AlignError::Zstd)?;
    }
    encoder.write_all(payload).map_err(AlignError::Zstd)?;
    encoder.finish().map_err(AlignError::Zstd)
}

fn compress(payload: &[u8], attempt: Attempt, is_large: bool) -> Result<Vec<u8>, AlignError> {
    let started = Instant::now();
    let candidate = if is_large || attempt.window_log > 0 {
        compress_stream(payload, attempt)?
    } else {
        zstd::bulk::compress(payload, attempt.level).map_err(AlignError::Zstd)?
    };
    stats::record(|s| {
        if attempt.window_log > 0 {
            s.ldm_attempts += 1;
        } else {
            s.zstd_attempts += 1;
        }
        s.compress += started.elapsed();
    });
    Ok(candidate)
}

pub(super) fn frame_len(payload: &[u8], level: i32) -> Result<usize, AlignError> {
    let is_large = payload.len() > LARGE_PAYLOAD_BYTES;
    let window_log = ZSTD_LDM_FALLBACKS
        .iter()
        .filter(|_| is_large && level > ZSTD_LEVELS_LARGE[1])
        .find(|(ldm_level, _)| *ldm_level >= level)
        .map_or(0, |(_, window_log)| *window_log);
    compress(payload, Attempt { level, window_log }, is_large).map(|frame| frame.len())
}

fn fits(len: usize, budget: usize) -> bool {
    len + SKIPPABLE_HEADER <= budget
}

struct Ladder<'a> {
    payload: &'a [u8],
    is_large: bool,
    budget: usize,
    warm: Option<(Attempt, Vec<u8>)>,
    smallest: usize,
    lowest_level: i32,
}

impl Ladder<'_> {
    fn try_attempt(&mut self, attempt: Attempt) -> Result<Result<Vec<u8>, usize>, AlignError> {
        let candidate = match self.warm.take() {
            Some((warm, bytes)) if warm == attempt => bytes,
            other => {
                self.warm = other;
                compress(self.payload, attempt, self.is_large)?
            }
        };
        let len = candidate.len();
        self.smallest = self.smallest.min(len);
        Ok(if fits(len, self.budget) {
            Ok(candidate)
        } else {
            Err(len)
        })
    }

    fn climb(&mut self) -> Result<Option<(Attempt, Vec<u8>)>, AlignError> {
        let levels: &[i32] = if self.is_large {
            &ZSTD_LEVELS_LARGE
        } else {
            &ZSTD_LEVELS
        };
        let len = self.payload.len();
        let skip_to_ldm = self.is_large && len >= self.budget.saturating_mul(HIGH_RATIO_LDM_FACTOR);
        let mut skip_mid_levels = false;
        if !skip_to_ldm {
            for (idx, &level) in levels.iter().enumerate() {
                if level < self.lowest_level || (skip_mid_levels && level < 14) {
                    continue;
                }
                let attempt = Attempt {
                    level,
                    window_log: 0,
                };
                let got = match self.try_attempt(attempt)? {
                    Ok(frame) => return Ok(Some((attempt, frame))),
                    Err(len) => len,
                };
                if self.is_large && idx == 0 && got > self.budget.saturating_add(self.budget / 6) {
                    break;
                }
                if !self.is_large
                    && idx == 0
                    && len >= HEAVY_SKIN_PAYLOAD_BYTES
                    && got > self.budget.saturating_add(self.budget / 10)
                {
                    skip_mid_levels = true;
                }
            }
        }
        if self.is_large {
            for &(level, window_log) in &ZSTD_LDM_FALLBACKS {
                if level < self.lowest_level {
                    continue;
                }
                let attempt = Attempt { level, window_log };
                if let Ok(frame) = self.try_attempt(attempt)? {
                    return Ok(Some((attempt, frame)));
                }
            }
        }
        Ok(None)
    }
}

pub(super) fn fit_frame(
    payload: &[u8],
    csz: usize,
    usz: usize,
    checksum: u64,
    known_level: Option<i32>,
) -> Result<Vec<u8>, AlignError> {
    let budget = prefix_budget(csz);
    let is_large = payload.len() > LARGE_PAYLOAD_BYTES;
    let slot: SlotKey = (csz, usz, checksum);
    let mut ladder = Ladder {
        payload,
        is_large,
        budget,
        warm: None,
        smallest: usize::MAX,
        lowest_level: known_level.unwrap_or(0),
    };
    if known_level.is_none()
        && let Some(attempt) = warm_attempt(slot)
    {
        let candidate = compress(payload, attempt, is_large)?;
        ladder.smallest = candidate.len();
        if fits(candidate.len(), budget) {
            stats::record(|s| s.warm_hits += 1);
            return Ok(candidate);
        }
        ladder.warm = Some((attempt, candidate));
    }
    match ladder.climb()? {
        Some((attempt, frame)) => {
            if known_level.is_none() {
                remember_warm(slot, attempt);
            }
            Ok(frame)
        }
        None => {
            stats::record(|s| s.too_large += 1);
            Err(AlignError::PayloadTooLarge {
                compressed: ladder.smallest.saturating_add(SKIPPABLE_HEADER),
                budget,
                csz,
            })
        }
    }
}
