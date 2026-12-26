use super::plan::ANY_CHAMPION;
use super::*;
use bullet_app::mods_store::{Content, content_of};
use bullet_core::mods::{ModEntry, ModRoot, ModSelection};

const LISTED_FOR: Duration = Duration::from_secs(60);
pub(super) const MOST_MODS: usize = 24;
pub(super) const MOST_BYTES: u64 = 512 << 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct LibraryMod {
    pub(super) id: String,
    pub(super) skin: bool,
    pub(super) bytes: u64,
    pub(super) stamp: u64,
}

impl LibraryMod {
    fn of(entry: &ModEntry, skin: bool) -> Self {
        let content = content_of(&entry.path).unwrap_or_else(|e| {
            debug!(mod_id = %entry.id, error = %e, "A mod could not be read; it is not planned ahead");
            Content {
                bytes: u64::MAX,
                stamp: 0,
            }
        });
        Self {
            id: entry.id.clone(),
            skin,
            bytes: content.bytes,
            stamp: content.stamp,
        }
    }

    fn champion(&self) -> u32 {
        self.id
            .split('/')
            .nth(1)
            .and_then(|folder| folder.parse().ok())
            .unwrap_or(ANY_CHAMPION)
    }

    fn alone(&self) -> (u32, ModSelection) {
        let mut selection = ModSelection::default();
        if self.skin {
            let champion = self.champion();
            selection.skin.insert(champion, self.id.clone());
            return (champion, selection);
        }
        selection.others.push(self.id.clone());
        (ANY_CHAMPION, selection)
    }
}

pub(super) fn plans_of(
    mods: &[LibraryMod],
    selected: &ModSelection,
) -> Vec<(ArmKey, ModSelection)> {
    let mut left = MOST_BYTES;
    mods.iter()
        .filter(|entry| {
            !selected.skin.values().any(|id| *id == entry.id)
                && !selected.ordered_ids(None).contains(&entry.id.as_str())
        })
        .filter(|entry| match left.checked_sub(entry.bytes) {
            Some(rest) => {
                left = rest;
                true
            }
            None => false,
        })
        .filter_map(|entry| {
            let (champion, selection) = entry.alone();
            if is_classic(champion) {
                return None;
            }
            build_key(champion, None, &selection, None, 0).map(|key| (key, selection))
        })
        .take(MOST_MODS)
        .collect()
}

#[derive(Default)]
pub(super) struct Library {
    listed: Option<(std::time::Instant, Vec<LibraryMod>)>,
    plans: Vec<(ArmKey, ModSelection)>,
    changed: bool,
}

impl Library {
    pub(super) fn picks(
        &mut self,
        roots: &[ModRoot],
        state: &bullet_core::state::AppState,
    ) -> Vec<(ArmKey, WarmReason)> {
        let idle = state.phase == GamePhase::None || state.phase.is_before_champ_select();
        let tft = state
            .queue
            .as_ref()
            .is_some_and(bullet_core::state::QueueInfo::is_tft);
        if !idle || !state.lcu_connected || tft {
            return Vec::new();
        }
        if self
            .listed
            .as_ref()
            .is_none_or(|(at, _)| at.elapsed() >= LISTED_FOR)
        {
            self.relist(installed(roots));
        }
        let mods = self.listed.as_ref().map_or(&[][..], |(_, mods)| mods);
        self.plans = plans_of(mods, &state.mods);
        self.known().collect()
    }

    fn relist(&mut self, mods: Vec<LibraryMod>) {
        self.changed |= self.listed.as_ref().is_some_and(|(_, seen)| *seen != mods);
        self.listed = Some((std::time::Instant::now(), mods));
    }

    pub(super) fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }

    pub(super) fn known(&self) -> impl Iterator<Item = (ArmKey, WarmReason)> + '_ {
        self.plans.iter().map(|(key, _)| (*key, WarmReason::Spare))
    }

    pub(super) fn selection_of(&self, key: ArmKey) -> Option<ModSelection> {
        self.plans
            .iter()
            .find(|(planned, _)| *planned == key)
            .map(|(_, selection)| selection.clone())
    }
}

fn installed(roots: &[ModRoot]) -> Vec<LibraryMod> {
    let shared = bullet_core::mods::scan_catalog(roots, None, &|_| true);
    let skins = bullet_core::mods::scan_all_skin_mods(roots);
    shared
        .map
        .iter()
        .chain(&shared.font)
        .chain(&shared.announcer)
        .chain(&shared.others)
        .map(|entry| LibraryMod::of(entry, false))
        .chain(skins.iter().map(|entry| LibraryMod::of(entry, true)))
        .collect()
}

impl InjectionTrigger {
    pub(super) async fn mods_to_warm(
        &self,
        key: ArmKey,
        alone: Option<ModSelection>,
    ) -> Option<Vec<String>> {
        let Some(selection) = alone else {
            return self.collect_mods(key, false).await;
        };
        debug!(
            mods = ?selection.ordered_ids(Some(key.champ_id)),
            "An installed mod that is not selected is planned ahead, so picking it in champion select is quick"
        );
        let staged = self.stage_custom_mods(selection, vec![key.champ_id]).await;
        (!staged.is_empty()).then_some(staged)
    }
}

#[cfg(test)]
mod tests;
