use super::*;

pub(crate) const WARM_DEBOUNCE: Duration = Duration::from_millis(1200);
const REMEMBERED: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WarmReason {
    Lobby,
    ChampSelect,
    Reconnect,
}

pub(crate) fn predicted_pick(state: &bullet_core::state::AppState) -> Option<(ArmKey, WarmReason)> {
    let reason = if state.phase == GamePhase::Reconnect {
        WarmReason::Reconnect
    } else if state.phase.is_champ_select() {
        WarmReason::ChampSelect
    } else if state.phase.is_before_champ_select() {
        WarmReason::Lobby
    } else {
        return None;
    };
    let tft = state
        .queue
        .as_ref()
        .is_some_and(bullet_core::state::QueueInfo::is_tft);
    if !state.lcu_connected || tft {
        return None;
    }
    if matches!(wanted_skin_when(state, true), WantedSkin::Skin(_)) {
        return None;
    }
    let target = state.overlay_target.as_ref()?;
    let champ_id = target.champion_id;
    let entry_id = target.package_entry_id();
    if is_classic(champ_id) || bullet_core::selection::is_base_skin(entry_id, champ_id) {
        return None;
    }
    let (party, _) = party_skins(state);
    let party = bullet_core::party::party_fingerprint(&party);
    build_key(champ_id, Some(entry_id), &state.mods, None, party).map(|key| (key, reason))
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct WarmStep {
    pub(crate) cancel_running: bool,
    pub(crate) start: Option<ArmKey>,
    pub(crate) skipped: Option<ArmKey>,
}

#[derive(Debug, Default)]
pub(crate) struct WarmTracker {
    seen: Option<ArmKey>,
    running: Option<ArmKey>,
    queued: Option<ArmKey>,
    warmed: Vec<ArmKey>,
}

impl WarmTracker {
    pub(crate) fn observe(&mut self, predicted: Option<ArmKey>, busy: bool) -> WarmStep {
        let wanted = predicted.filter(|_| !busy);
        if wanted == self.seen {
            return WarmStep::default();
        }
        self.seen = wanted;
        self.queued = None;
        let mut step = WarmStep {
            cancel_running: self.running.is_some() && self.running != wanted,
            ..WarmStep::default()
        };
        let Some(key) = wanted else {
            return step;
        };
        if self.warmed.contains(&key) {
            step.skipped = Some(key);
        } else if self.running.is_some() && self.running != Some(key) {
            self.queued = Some(key);
        } else if self.running.is_none() {
            self.running = Some(key);
            step.start = Some(key);
        }
        step
    }

    pub(crate) fn finished(&mut self, key: ArmKey, warmed: bool) -> Option<ArmKey> {
        if self.running == Some(key) {
            self.running = None;
        }
        if warmed && !self.warmed.contains(&key) {
            if self.warmed.len() == REMEMBERED {
                self.warmed.remove(0);
            }
            self.warmed.push(key);
        }
        let next = self
            .queued
            .take()
            .filter(|next| !self.warmed.contains(next))?;
        self.running = Some(next);
        Some(next)
    }

    pub(crate) fn stop(&mut self) -> bool {
        self.seen = None;
        self.queued = None;
        self.running.is_some()
    }
}
