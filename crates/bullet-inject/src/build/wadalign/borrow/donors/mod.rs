mod loot;

pub use loot::loot_donors;

use super::fonts::discover_font_donors;
use crate::build::wadalign::host_index::HostIndex;
use std::collections::HashMap;
use std::path::Path;

pub const STATIC_TIER: u8 = 0;
pub const LOOT_TIER: u8 = 1;

pub const UNLOADED_DONOR_PATHS: [&str; 48] = [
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
    "ASSETS/Maps/Particles/TFT/Booms/Style2_base_Warwick/Style2_base_Warwick_boom_mesh01.scb",
    "ASSETS/Maps/Particles/TFT/Booms/Chibi_Leesin/Chibi_Leesin_Boom_Model.scb",
    "ASSETS/Maps/Particles/TFT/Booms/BrushSmash/BP_Boom_BrushStrikes_86.scb",
    "ASSETS/Maps/Particles/TFT/Zooms/Portal1_MoonForest/MoonForest_Tree.scb",
    "ASSETS/Maps/Particles/TFT/Booms/Merdragon/TFT_Boom_Merdragon_T3_Bullets.scb",
    "ASSETS/Maps/Particles/TFT/Booms/HextechBomb/TFT6_HextechBomb_MushroomExplosion_Top.scb",
    "ASSETS/Maps/Particles/TFT/Booms/Chibi_Blitzcrank_SpaceGroove/Blitzcrank_SpaceGroove_Trail01.scb",
    "ASSETS/Maps/Particles/TFT/Zooms/Portal1_SpaceBlackhole/Middle_03.scb",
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

#[cfg(test)]
mod tests;
