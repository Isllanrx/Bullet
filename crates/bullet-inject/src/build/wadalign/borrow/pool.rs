use super::banks::{BankDonor, BankKind};
use super::fonts::discover_font_donors;
use crate::build::wadalign::host_index::HostIndex;
use bullet_wad::CompressionType;
use bullet_wad::align::{SlotSpec, bank_stem, holds_patch};
use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

const GLOBAL_WAD: &str = "global.wad.client";
const UI_WAD: &str = "ui.wad.client";
const FONT_RESERVE_THRESHOLD: usize = 1_500_000;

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
}

#[derive(Debug)]
pub struct HostNeed<'a> {
    pub wad: Option<&'a Path>,
    pub payload_len: usize,
    pub prefer_ext: Option<&'a str>,
}

impl BorrowSlot {
    fn extension(&self) -> Option<&str> {
        self.path
            .as_deref()
            .and_then(|path| path.rsplit_once('.'))
            .map(|(_, ext)| ext)
    }

    fn can_host(&self, need: &HostNeed<'_>) -> bool {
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
    verify_clean_on_take: bool,
}

pub const UNLOADED_DONOR_PATHS: [&str; 40] = [
    "ASSETS/UX/TFT/Mograph/Playbooks/Champions/Legend_FullScreen_MasterYi_2048.tex",
    "ASSETS/UX/TFT/Mograph/Playbooks/Champions/Legend_FullScreen_Vladimir_2048.tex",
    "ASSETS/UX/TFT/Mograph/Playbooks/Champions/Legend_FullScreen_Ornn_2048.tex",
    "ASSETS/UX/TFT/Mograph/Playbooks/Champions/Legend_FullScreen_Bard_2048.tex",
    "ASSETS/UX/TFT/Mograph/Playbooks/Champions/Legend_FullScreen_Draven_2048.tex",
    "ASSETS/UX/TFT/Mograph/Playbooks/Champions/Legend_FullScreen_AurelionSol_2048.tex",
    "ASSETS/UX/TFT/Mograph/Playbooks/Champions/Legend_FullScreen_TwistedFate_2048.tex",
    "ASSETS/UX/TFT/Mograph/Playbooks/Champions/Legend_FullScreen_TahmKench_2048.tex",
    "ASSETS/UX/TFT/Mograph/Playbooks/Champions/Legend_FullScreen_LeeSin_2048.tex",
    "ASSETS/UX/TFT/Mograph/Playbooks/Champions/Legend_FullScreen_Caitlyn_2048.tex",
    "ASSETS/Maps/Particles/TFT/Booms/UnboundLeblanc_Coven/PetStyleTwoLeblanc_Coven_Boom_AlterEgo.skn",
    "ASSETS/Maps/Particles/TFT/Booms/Chibi_Leesin_DragonFist/PetChibiLeeSin_DragonFist_Boom_ANM2.skn",
    "ASSETS/Maps/Particles/TFT/Zooms/Portal2_Worlds2025/TFT_Portal2_Worlds2025_Yunara_Ani_ZoomArrive.skn",
    "ASSETS/Loot/Companions/Ghosty/Loot_Ghosty_Sentinel_Sentinel1_Tier1.tex",
    "ASSETS/Loot/Companions/Buglet/Loot_Buglet_Sentinel_Sentinel1_Tier1.tex",
    "ASSETS/Loot/Companions/Gargoyle/Loot_Gargoyle_Sentinel_Sentinel1_Tier1.tex",
    "ASSETS/Loot/Companions/SGPig/Loot_SGPig_Lovestruck_Tier3.tex",
    "ASSETS/Loot/Companions/SGPig/Loot_SGPig_Firecracker_Tier3.tex",
    "ASSETS/Loot/Companions/SGPig/Loot_SGPig_Fuwa_Tier3.tex",
    "ASSETS/UX/TFT/Mograph/Playbooks/Champions/Legend_FullScreen_Urf_2048.tex",
    "ASSETS/UX/TFT/Mograph/Playbooks/Champions/Legend_FullScreen_Pengu_2048.tex",
    "ASSETS/UX/TFT/RotationalShop/Content/ChibiOfficeAatrox/Chibi_Salaryman_Aatrox-2x-PC.tex",
    "ASSETS/UX/TFT/RotationalShop/Content/PenguBirthday/Rotational_Shop_Mythic_Chibi_PenguBirthday_Mobile.tex",
    "ASSETS/UX/TFT/RotationalShop/Content/Portal2026Worlds/Mythic_Portal_T1-Worlds-2026-2x-PC.tex",
    "ASSETS/UX/TFT/RotationalShop/Content/PortalIreliasUnfoldingTales/Mythic_Portal_IreliasUnfoldingTales-2x-PC.tex",
    "ASSETS/UX/TFT/RotationalShop/Content/ChibiShyvannaImmortalJourney/Chibi_Immortal-Journey-Shyvana-2x-PC.tex",
    "ASSETS/UX/TFT/RotationalShop/Content/BoomTangerineBurst/MythicStore_TangerineBurst_Boom.tex",
    "ASSETS/UX/TFT/RotationalShop/Content/ChibiHighNoonAshe/Chibi_HighNoonAshe-1x-Mobile.tex",
    "ASSETS/UX/TFT/RotationalShop/Content/PortalBattleBoss/Portal_BattleBoss_PC.tex",
    "ASSETS/UX/TFT/RotationalShop/Content/Set5HarmonyArena/MythicStore_RealmOfHarmony_Arena.tex",
    "ASSETS/UX/TFT/RotationalShop/Content/BoomViCeaseAndDesist/MythicStore_CeaseAndDesist_BaseVi_Tier1.tex",
    "ASSETS/UX/TFT/RotationalShop/Content/BoomGetJinxed/MythicStore_MegaDeathRocket_BaseJinx.tex",
    "ASSETS/UX/TFT/RotationalShop/Content/ArenaShimmerstone/MythicStore_ShimmerstoneFields_Arena.tex",
    "ASSETS/UX/TFT/RotationalShop/Content/ArenaPrancieRetreat/MythicStore_PranciesRetreat_Arena.tex",
    "ASSETS/UX/TFT/RotationalShop/Content/BoomT1HerosEntrance/Mythic_Boom_T1_Galio_Boom-2x-PC.tex",
    "ASSETS/UX/TFT/RotationalShop/Content/BoomMorganaSoulShackles/MythicStore_SoulShackles_BaseMorgana.tex",
    "ASSETS/UX/TFT/RotationalShop/Content/BoomUnboundSpiritBlossomAphelios/Mythic_Boom_Unbound_SpiritBlossom-Aphelios-2x-PC.tex",
    "ASSETS/UX/TFT/RotationalShop/Content/BoomArcaneVi/MythicStore_CeaseAndDesist_Arcane_Vi.tex",
    "ASSETS/UX/TFT/RotationalShop/Content/BoomSeismicShard/MythicStore_SeismicShard_BaseMalphite.tex",
    "ASSETS/UX/TFT/RotationalShop/Content/ArenaCelebrationTomorrow/MythicStore_CelebrationOfTomorrow_Arena.tex",
];

#[must_use]
pub fn unloaded_donors() -> HashMap<u64, String> {
    UNLOADED_DONOR_PATHS
        .iter()
        .map(|path| (bullet_wad::hash::wad_path_hash(path), (*path).to_string()))
        .collect()
}

#[must_use]
pub fn skips_unloaded_donors(map_id: Option<u32>) -> bool {
    map_id == Some(22)
}

#[must_use]
pub fn unloaded_donors_for(game_dir: &Path, hosts: &HostIndex) -> HashMap<u64, String> {
    let mut donors = if skips_unloaded_donors(crate::build::wadalign::active_map_id()) {
        HashMap::new()
    } else {
        unloaded_donors()
    };
    donors.extend(discover_font_donors(game_dir, hosts));
    donors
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
        let mut slots = Vec::new();
        let mut seen: HashSet<u64> = HashSet::new();
        for host_slots in hosts.values() {
            for slot in host_slots {
                if slot.shared || !is_global_wad(slot.wad_path.as_path()) {
                    continue;
                }
                let Some(donor_path) = donors.get(&slot.path_hash) else {
                    continue;
                };
                if !matches!(slot.spec.kind, CompressionType::Zstd | CompressionType::Raw) {
                    continue;
                }
                if !seen.insert(slot.path_hash) {
                    continue;
                }
                slots.push(BorrowSlot {
                    wad_path: slot.wad_path.clone(),
                    path_hash: slot.path_hash,
                    path: Some(paths.get(&slot.path_hash).unwrap_or(donor_path).clone()),
                    data_offset: slot.data_offset,
                    spec: slot.spec,
                });
            }
        }
        slots.sort_by_key(|s| (s.spec.usz, s.spec.csz, s.path_hash, s.data_offset));
        Self {
            slots,
            banks: Vec::new(),
            verify_clean_on_take: false,
        }
    }

    pub fn with_banks(mut self, banks: Vec<BankDonor>) -> Self {
        self.banks = banks;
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
        let key = (
            slot.spec.usz,
            slot.spec.csz,
            slot.path_hash,
            slot.data_offset,
        );
        let at = self
            .slots
            .partition_point(|s| (s.spec.usz, s.spec.csz, s.path_hash, s.data_offset) < key);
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
                    (!same_stem, b.tier, b.spec.usz, b.spec.csz)
                })
                .map(|(index, _)| index)?;
            let candidate = self.banks.remove(best);
            if self.is_clean_slot(&candidate.wad_path, candidate.data_offset, candidate.spec) {
                return Some(candidate);
            }
        }
    }

    pub fn take_fitting(&mut self, min_usz: usize, min_csz: usize) -> Option<BorrowSlot> {
        loop {
            let index = self.slots.iter().position(|slot| {
                slot.spec.kind == CompressionType::Zstd
                    && slot.spec.usz >= min_usz
                    && slot.spec.csz >= min_csz
            })?;
            let candidate = self.slots.remove(index);
            if self.is_clean_slot(&candidate.wad_path, candidate.data_offset, candidate.spec) {
                return Some(candidate);
            }
        }
    }

    pub fn take_host(&mut self, need: &HostNeed<'_>) -> Option<BorrowSlot> {
        let save_fonts = need.payload_len <= FONT_RESERVE_THRESHOLD && need.wad.is_none();
        loop {
            let pick = |allow_ui: bool| {
                need.prefer_ext
                    .and_then(|ext| {
                        self.slots.iter().position(|s| {
                            (allow_ui || !is_ui_wad(&s.wad_path))
                                && s.can_host(need)
                                && s.extension() == Some(ext)
                        })
                    })
                    .or_else(|| {
                        self.slots
                            .iter()
                            .position(|s| (allow_ui || !is_ui_wad(&s.wad_path)) && s.can_host(need))
                    })
            };
            let index = if save_fonts {
                pick(false).or_else(|| pick(true))?
            } else {
                pick(true)?
            };
            let candidate = self.slots.remove(index);
            if self.is_clean_slot(&candidate.wad_path, candidate.data_offset, candidate.spec) {
                return Some(candidate);
            }
        }
    }

    pub fn take_host_big(&mut self, need: &HostNeed<'_>) -> Option<BorrowSlot> {
        loop {
            let index = self.slots.iter().rposition(|s| s.can_host(need))?;
            let candidate = self.slots.remove(index);
            if self.is_clean_slot(&candidate.wad_path, candidate.data_offset, candidate.spec) {
                return Some(candidate);
            }
        }
    }
}

#[cfg(test)]
#[path = "pool_tests/mod.rs"]
mod tests;
