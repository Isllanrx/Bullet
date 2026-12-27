pub type SkinId = u32;

pub type ChampionId = u32;

pub type ChromaId = u32;

#[must_use]
pub fn is_base_skin(skin_id: SkinId, champion_id: ChampionId) -> bool {
    skin_id == 0 || skin_id == champion_id * 1000
}

pub const CLASSIC_CHAMPION_OFFSET: u32 = 60_000;
pub const CLASSIC_SKIN_OFFSET: u32 = 60_000_000;
pub const CLASSIC_DEFAULT_SLOTS: [u32; 3] = [0, 301, 302];

#[must_use]
pub fn is_default_look(skin_id: SkinId, champion_id: ChampionId) -> bool {
    is_base_skin(skin_id, champion_id)
        || (CLASSIC_CHAMPION_OFFSET..CLASSIC_SKIN_OFFSET).contains(&champion_id)
            && skin_id
                .checked_sub(champion_id.saturating_mul(1000))
                .is_some_and(|slot| CLASSIC_DEFAULT_SLOTS.contains(&slot))
}
