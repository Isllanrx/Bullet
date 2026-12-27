mod matching;

use super::pool::{BorrowSlot, CandidatePool, HostNeed};
use crate::build::wadalign::plan::pad_to_slot;
use crate::build::wadalign::stats::{self, Failure};
use bullet_wad::CompressionType;
use bullet_wad::align::{
    AlignError, SKIPPABLE_HEADER, SlotSpec, align_raw_chunk, align_zstd_chunk_from, raw_slot_takes,
    zstd_frame_len,
};
use bullet_wad::prop::{dummy_entry_cost, is_prop};
use matching::Matching;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use tracing::{debug, trace};

const LEVELS: [i32; 3] = [3, 14, 22];
const BEST_GAIN_PERCENT: [usize; 3] = [55, 80, 100];

#[derive(Debug)]
pub struct Item<'a> {
    pub payload: &'a [u8],
    pub ext: Option<&'a str>,
    pub dummy_index: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    NoFit,
    PoolFull,
}

pub type Hosted = (BorrowSlot, Vec<u8>);

#[derive(Debug, Clone, Copy)]
struct Frame {
    tried: usize,
    level: i32,
    len: usize,
}

struct Assignment<'a> {
    pool: &'a CandidatePool,
    cancel: &'a AtomicBool,
    items: &'a [Item<'a>],
    fitting: Vec<Vec<usize>>,
    frames: Vec<Frame>,
    edges: Vec<Vec<usize>>,
    matching: Matching,
    every_tier: bool,
    clean: HashSet<usize>,
    gone: HashSet<usize>,
    refused: HashSet<(usize, usize)>,
}

fn frame_len(payload: &[u8], level: i32) -> usize {
    match zstd_frame_len(payload, level) {
        Ok(len) => len,
        Err(e) => {
            if stats::failed(Failure::AlignOther) {
                debug!(bytes = payload.len(), level, error = %e, "Mod file not compressible at this level; later failures are only counted");
            }
            usize::MAX
        }
    }
}

fn shape_fits(payload: &[u8], slot: &BorrowSlot) -> bool {
    match slot.spec.kind {
        CompressionType::Raw => raw_slot_takes(payload, slot.spec.usz),
        _ => {
            let gap = slot.spec.usz - payload.len();
            gap == 0 || !is_prop(payload) || gap >= dummy_entry_cost(0)
        }
    }
}

fn frame_fits(len: usize, slot: &BorrowSlot) -> bool {
    slot.spec.kind == CompressionType::Raw
        || len.saturating_add(SKIPPABLE_HEADER) <= slot.spec.budget()
}

impl<'a> Assignment<'a> {
    fn new(pool: &'a CandidatePool, items: &'a [Item<'a>], cancel: &'a AtomicBool) -> Self {
        let cancelled = || cancel.load(Ordering::Relaxed);
        let fitting: Vec<Vec<usize>> = items
            .iter()
            .map(|item| {
                if cancelled() {
                    return Vec::new();
                }
                let mut slots = pool.candidates(&HostNeed {
                    wad: None,
                    payload_len: item.payload.len(),
                    prefer_ext: item.ext,
                });
                slots.retain(|at| shape_fits(item.payload, pool.slot(*at)));
                slots
            })
            .collect();
        let frames = items
            .iter()
            .zip(&fitting)
            .map(|(item, slots)| Frame {
                tried: 1,
                level: LEVELS[0],
                len: if slots.is_empty() || cancelled() {
                    usize::MAX
                } else {
                    frame_len(item.payload, LEVELS[0])
                },
            })
            .collect();
        Self {
            pool,
            cancel,
            items,
            fitting,
            frames,
            edges: vec![Vec::new(); items.len()],
            matching: Matching::default(),
            every_tier: false,
            clean: HashSet::new(),
            gone: HashSet::new(),
            refused: HashSet::new(),
        }
    }

    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    fn open_slots(&self, item: usize) -> impl Iterator<Item = usize> + '_ {
        let len = self.items[item].payload.len();
        self.fitting[item].iter().copied().filter(move |at| {
            (self.every_tier || self.pool.is_first_choice(*at, len))
                && !self.gone.contains(at)
                && !self.refused.contains(&(item, *at))
        })
    }

    fn link(&mut self, item: usize) {
        let len = self.frames[item].len;
        self.edges[item] = self
            .open_slots(item)
            .filter(|at| frame_fits(len, self.pool.slot(*at)))
            .collect();
    }

    fn link_all(&mut self) {
        for item in 0..self.items.len() {
            self.link(item);
        }
    }

    fn refine(&mut self, item: usize) -> bool {
        while !self.cancelled() {
            let frame = self.frames[item];
            let Some(&level) = LEVELS.get(frame.tried) else {
                return false;
            };
            let hoped = frame.len / 100 * BEST_GAIN_PERCENT[frame.tried - 1];
            let gains = self.open_slots(item).any(|at| {
                let slot = self.pool.slot(at);
                !frame_fits(frame.len, slot) && frame_fits(hoped, slot)
            });
            if !gains {
                return false;
            }
            let len = frame_len(self.items[item].payload, level);
            self.frames[item].tried += 1;
            if len < frame.len {
                self.frames[item].level = level;
                self.frames[item].len = len;
            }
            let before = self.edges[item].len();
            self.link(item);
            if self.edges[item].len() > before {
                return true;
            }
        }
        false
    }

    fn settle(&mut self, item: usize) {
        let mut waiting = vec![item];
        while let Some(item) = waiting.pop() {
            while !self.cancelled()
                && let Err(tree) = self.matching.place(item, &self.edges)
            {
                if self.refine(item)
                    || (self.every_tier && tree.iter().any(|other| self.refine(*other)))
                {
                    continue;
                }
                match tree.into_iter().max().filter(|last| *last > item) {
                    Some(last) => {
                        self.matching.free(last);
                        waiting.push(last);
                    }
                    None => break,
                }
            }
        }
    }

    fn drop_patched(&mut self) {
        loop {
            let mut unread: Vec<usize> = (0..self.items.len())
                .filter_map(|item| self.matching.slot_of(item))
                .filter(|at| !self.clean.contains(at))
                .collect();
            if unread.is_empty() {
                return;
            }
            unread.sort_by_key(|at| {
                let slot = self.pool.slot(*at);
                (&slot.wad_path, slot.data_offset)
            });
            let mut homeless = Vec::new();
            for at in unread {
                if self.pool.is_clean(at) {
                    self.clean.insert(at);
                } else {
                    self.gone.insert(at);
                    homeless.extend(self.matching.item_of(at));
                }
            }
            for item in &homeless {
                self.matching.free(*item);
            }
            self.link_all();
            homeless.sort_unstable();
            for item in homeless {
                self.settle(item);
            }
        }
    }

    fn aligned(&mut self, item: usize, at: usize) -> Option<Vec<u8>> {
        let Item {
            payload,
            dummy_index,
            ..
        } = self.items[item];
        let spec = self.pool.slot(at).spec;
        stats::record(|s| s.slot_tries += 1);
        let chunk = if spec.kind == CompressionType::Raw {
            align_raw_chunk(payload, spec.csz, spec.checksum)
        } else if let Some(padded) = pad_to_slot(payload, spec.usz, dummy_index) {
            let level = self.frames[item].level;
            align_zstd_chunk_from(level, &padded, spec.csz, spec.usz, spec.checksum)
        } else {
            self.fitting[item].clear();
            return None;
        };
        match chunk {
            Ok(chunk) => Some(chunk),
            Err(e) => {
                trace!(error = %e, "Borrowed slot does not take the payload; the file is assigned again");
                if matches!(e, AlignError::PayloadTooLarge { .. }) {
                    self.refuse_no_larger(item, spec);
                }
                None
            }
        }
    }

    fn refuse_no_larger(&mut self, item: usize, spec: SlotSpec) {
        let tight = self.fitting[item].iter().copied().filter(|at| {
            let other = self.pool.slot(*at).spec;
            (other.kind, other.usz) == (spec.kind, spec.usz) && other.budget() <= spec.budget()
        });
        self.refused.extend(tight.map(|at| (item, at)));
    }

    fn solve(&mut self) -> HashMap<usize, (usize, Vec<u8>)> {
        for every_tier in [false, true] {
            self.every_tier = every_tier;
            self.link_all();
            for item in 0..self.items.len() {
                if self.matching.slot_of(item).is_none() {
                    self.settle(item);
                }
            }
        }
        let mut chunks: HashMap<usize, (usize, Vec<u8>)> = HashMap::new();
        while !self.cancelled() {
            self.drop_patched();
            let moved = (0..self.items.len()).find_map(|item| {
                let at = self.matching.slot_of(item)?;
                (chunks.get(&item).map(|(done, _)| *done) != Some(at)).then_some((item, at))
            });
            let Some((item, at)) = moved else {
                break;
            };
            if let Some(chunk) = self.aligned(item, at) {
                chunks.insert(item, (at, chunk));
                continue;
            }
            stats::record(|s| s.slot_rejects += 1);
            self.refused.insert((item, at));
            self.matching.free(item);
            self.link(item);
            self.settle(item);
        }
        let cancelled = self.cancelled();
        chunks.retain(|item, (at, _)| !cancelled && self.matching.slot_of(*item) == Some(*at));
        chunks
    }
}

pub fn host_items(
    pool: &mut CandidatePool,
    items: &[Item<'_>],
    cancel: &AtomicBool,
) -> Vec<Result<Hosted, Refusal>> {
    let mut assignment = Assignment::new(pool, items, cancel);
    let mut chunks = assignment.solve();
    let refusals: Vec<Refusal> = assignment
        .edges
        .iter()
        .map(|edges| {
            if edges.is_empty() {
                Refusal::NoFit
            } else {
                Refusal::PoolFull
            }
        })
        .collect();
    let mut gone = assignment.gone;
    let hosted = refusals
        .into_iter()
        .enumerate()
        .map(|(item, refusal)| {
            let (at, chunk) = chunks.remove(&item).ok_or(refusal)?;
            gone.insert(at);
            Ok((pool.slot(at).clone(), chunk))
        })
        .collect();
    pool.remove(&gone);
    hosted
}

#[cfg(test)]
mod tests;
