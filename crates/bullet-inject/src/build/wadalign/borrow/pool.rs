use super::banks::{BankDonor, BankKind};
use super::donors::{LOOT_TIER, STATIC_TIER};
use crate::build::wadalign::host_index::{HostIndex, HostSlot};
use crate::build::wadalign::plan::{Placement, dummy_index};
use bullet_wad::CompressionType;
use bullet_wad::align::{SlotSpec, bank_stem, holds_patch};
use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

const GLOBAL_WAD: &str = "global.wad.client";
const UI_WAD: &str = "ui.wad.client";
const FONT_RESERVE_THRESHOLD: usize = 1_500_000;
const MESH_EXTENSION: &str = "scb";

fn is_ui_wad(wad: &Path) -> bool {
    wad.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case(UI_WAD))
}

#[must_use]
pub fn is_global_wad(wad: &Path) -> bool {
    wad.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| {
            let name = name.to_ascii_lowercase();
            name == GLOBAL_WAD || name == UI_WAD
        })
}

#[derive(Debug, Clone)]
pub struct BorrowSlot {
    pub wad_path: PathBuf,
    pub path_hash: u64,
    pub path: Option<String>,
    pub data_offset: u64,
    pub spec: SlotSpec,
    pub tier: u8,
}

#[derive(Debug)]
pub struct HostNeed<'a> {
    pub wad: Option<&'a Path>,
    pub payload_len: usize,
    pub prefer_ext: Option<&'a str>,
}

impl BorrowSlot {
    fn order(&self) -> (u8, usize, usize, u64, u64) {
        (
            self.tier,
            self.spec.usz,
            self.spec.csz,
            self.path_hash,
            self.data_offset,
        )
    }

    pub fn placement(&self, chunk: Vec<u8>) -> Placement {
        Placement {
            wad_path: self.wad_path.clone(),
            data_offset: self.data_offset,
            checksum: self.spec.checksum,
            chunk,
        }
    }

    fn saves_font_for(&self, payload_len: usize) -> bool {
        payload_len <= FONT_RESERVE_THRESHOLD && is_ui_wad(&self.wad_path)
    }

    fn extension(&self) -> Option<&str> {
        self.path
            .as_deref()
            .and_then(|path| path.rsplit_once('.'))
            .map(|(_, ext)| ext)
    }

    fn reads_as(&self, ext: Option<&str>) -> bool {
        let mesh = |ext: &str| ext.eq_ignore_ascii_case(MESH_EXTENSION);
        !self.extension().is_some_and(mesh) || ext.is_some_and(mesh)
    }

    fn can_host(&self, need: &HostNeed<'_>) -> bool {
        if !self.reads_as(need.prefer_ext) {
            return false;
        }
        if let Some(wad) = need.wad {
            if self.wad_path != wad {
                return false;
            }
        }
        match self.spec.kind {
            CompressionType::Zstd => self.spec.can_host_zstd(need.payload_len),
            CompressionType::Raw => self.spec.can_host_raw(need.payload_len),
            _ => false,
        }
    }
}

#[derive(Debug, Default, Clone)]
pub struct CandidatePool {
    slots: Vec<BorrowSlot>,
    banks: Vec<BankDonor>,
    homes: HashSet<PathBuf>,
    dummies: usize,
    verify_clean_on_take: bool,
}

fn slot_already_patched(wad: &Path, offset: u64, csz: usize) -> bool {
    use crate::build::wadalign::stats;
    stats::record(|s| s.guard_reads += 1);
    let read = std::fs::File::open(wad).and_then(|mut file| {
        file.seek(SeekFrom::Start(offset))?;
        let mut buf = vec![0u8; csz];
        file.read_exact(&mut buf)?;
        Ok(buf)
    });
    match read {
        Ok(buf) => holds_patch(&buf),
        Err(e) => {
            if stats::failed(stats::Failure::GuardRead) {
                tracing::warn!(wad = %wad.display(), offset, error = %e, "Borrow slot not readable for the patch guard; it is treated as clean, later failures are only counted");
            }
            false
        }
    }
}

impl CandidatePool {
    pub fn from_index(
        hosts: &HostIndex,
        paths: &HashMap<u64, String>,
        donors: &HashMap<u64, String>,
    ) -> Self {
        let mut pool = Self::default();
        let slots = hosts
            .values()
            .flatten()
            .filter(|slot| is_global_wad(&slot.wad_path))
            .collect();
        pool.lend(slots, STATIC_TIER, |hash| {
            let donor = donors.get(&hash)?;
            Some(paths.get(&hash).unwrap_or(donor).clone())
        });
        pool
    }

    pub fn with_loot(
        mut self,
        hosts: &HostIndex,
        loot: &HashMap<u64, String>,
        named: &HashSet<u64>,
    ) -> Self {
        let slots = hosts
            .values()
            .flatten()
            .filter(|slot| is_global_wad(&slot.wad_path) && !is_ui_wad(&slot.wad_path))
            .filter(|slot| !named.contains(&slot.path_hash))
            .collect();
        self.lend(slots, LOOT_TIER, |hash| loot.get(&hash).cloned());
        self
    }

    fn lend(
        &mut self,
        mut slots: Vec<&HostSlot>,
        tier: u8,
        path_of: impl Fn(u64) -> Option<String>,
    ) {
        slots.sort_by_key(|slot| {
            (
                is_ui_wad(&slot.wad_path),
                slot.path_hash,
                slot.data_offset,
                &slot.wad_path,
            )
        });
        let mut seen: HashSet<u64> = self.slots.iter().map(|slot| slot.path_hash).collect();
        for slot in slots {
            if slot.shared
                || !matches!(slot.spec.kind, CompressionType::Zstd | CompressionType::Raw)
            {
                continue;
            }
            let Some(path) = path_of(slot.path_hash) else {
                continue;
            };
            if !seen.insert(slot.path_hash) {
                continue;
            }
            self.slots.push(BorrowSlot {
                wad_path: slot.wad_path.clone(),
                path_hash: slot.path_hash,
                path: Some(path),
                data_offset: slot.data_offset,
                spec: slot.spec,
                tier,
            });
        }
        self.slots.sort_by_key(BorrowSlot::order);
    }

    pub fn with_banks(mut self, banks: Vec<BankDonor>, homes: HashSet<PathBuf>) -> Self {
        self.banks = banks;
        self.homes = homes;
        self
    }

    pub fn enable_lazy_patch_guard(&mut self) {
        self.verify_clean_on_take = true;
    }

    fn is_clean_slot(&self, wad: &Path, offset: u64, spec: SlotSpec) -> bool {
        !self.verify_clean_on_take
            || spec.kind != CompressionType::Zstd
            || !slot_already_patched(wad, offset, spec.csz)
    }

    pub fn exclude_hashes(&mut self, hashes: &HashSet<u64>) {
        self.slots.retain(|s| !hashes.contains(&s.path_hash));
        self.banks.retain(|b| !hashes.contains(&b.path_hash));
    }

    pub fn exclude_slots(&mut self, used: &HashSet<(PathBuf, u64)>) {
        self.slots
            .retain(|s| !used.contains(&(s.wad_path.clone(), s.data_offset)));
        self.banks
            .retain(|b| !used.contains(&(b.wad_path.clone(), b.data_offset)));
    }

    pub fn len(&self) -> usize {
        self.slots.len()
    }

    pub fn bank_len(&self) -> usize {
        self.banks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    pub fn release(&mut self, slot: BorrowSlot) {
        let at = self.slots.partition_point(|s| s.order() < slot.order());
        self.slots.insert(at, slot);
    }

    pub fn release_bank(&mut self, bank: BankDonor) {
        let key = (bank.tier, bank.spec.usz, bank.spec.csz, bank.path_hash);
        let at = self
            .banks
            .partition_point(|b| (b.tier, b.spec.usz, b.spec.csz, b.path_hash) < key);
        self.banks.insert(at, bank);
    }

    pub fn take_bank(
        &mut self,
        kind: BankKind,
        payload_len: usize,
        prefer_stem: Option<&str>,
    ) -> Option<BankDonor> {
        loop {
            let best = self
                .banks
                .iter()
                .enumerate()
                .filter(|(_, b)| b.kind == kind && b.spec.usz >= payload_len)
                .min_by_key(|(_, b)| {
                    let same_stem = prefer_stem
                        .is_some_and(|stem| bank_stem(&b.path).eq_ignore_ascii_case(stem));
                    (
                        !same_stem,
                        b.tier,
                        !self.homes.contains(&b.wad_path),
                        (b.spec.usz, b.spec.csz, b.data_offset, &b.wad_path),
                    )
                })
                .map(|(index, _)| index)?;
            let candidate = self.banks.remove(best);
            if self.is_clean_slot(&candidate.wad_path, candidate.data_offset, candidate.spec) {
                return Some(candidate);
            }
        }
    }

    pub fn settle_in(&mut self, wad: &Path) {
        self.homes.insert(wad.to_path_buf());
    }

    pub fn take_fitting(&mut self, min_usz: usize, min_csz: usize) -> Option<BorrowSlot> {
        loop {
            let (index, _) = self
                .slots
                .iter()
                .enumerate()
                .filter(|(_, slot)| {
                    slot.spec.kind == CompressionType::Zstd
                        && slot.reads_as(Some("bin"))
                        && slot.spec.usz >= min_usz
                        && slot.spec.csz >= min_csz
                })
                .min_by_key(|(_, slot)| slot.saves_font_for(min_usz))?;
            let candidate = self.slots.remove(index);
            if self.is_clean_slot(&candidate.wad_path, candidate.data_offset, candidate.spec) {
                return Some(candidate);
            }
        }
    }

    pub fn candidates(&self, need: &HostNeed<'_>) -> Vec<usize> {
        let mut fitting: Vec<usize> = (0..self.slots.len())
            .filter(|at| self.slots[*at].can_host(need))
            .collect();
        fitting.sort_by_key(|at| {
            let slot = &self.slots[*at];
            (
                need.wad.is_none() && slot.saves_font_for(need.payload_len),
                slot.tier,
                need.prefer_ext.is_none() || slot.extension() != need.prefer_ext,
            )
        });
        fitting
    }

    pub fn is_first_choice(&self, at: usize, payload_len: usize) -> bool {
        let slot = &self.slots[at];
        slot.tier == STATIC_TIER && !slot.saves_font_for(payload_len)
    }

    pub fn slot(&self, at: usize) -> &BorrowSlot {
        &self.slots[at]
    }

    pub fn is_clean(&self, at: usize) -> bool {
        let slot = &self.slots[at];
        self.is_clean_slot(&slot.wad_path, slot.data_offset, slot.spec)
    }

    pub fn remove(&mut self, gone: &HashSet<usize>) {
        let mut at = 0usize;
        self.slots.retain(|_| {
            at += 1;
            !gone.contains(&(at - 1))
        });
    }

    pub fn left(&self, tier: u8) -> usize {
        self.slots.iter().filter(|slot| slot.tier == tier).count()
    }

    pub fn next_dummy(&mut self) -> u32 {
        let nth = self.dummies;
        self.dummies += 1;
        dummy_index(nth)
    }

    #[cfg(test)]
    pub fn take_host(&mut self, need: &HostNeed<'_>) -> Option<BorrowSlot> {
        let best = self
            .candidates(need)
            .into_iter()
            .find(|at| self.is_clean(*at))?;
        Some(self.slots.remove(best))
    }
}

#[cfg(test)]
#[path = "pool_tests/mod.rs"]
mod tests;
