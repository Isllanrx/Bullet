use super::*;

pub(crate) const WARM_DEBOUNCE: Duration = Duration::from_millis(1200);
const REMEMBERED: usize = 64;
const IDLE_CHAMPIONS: usize = 8;
pub(super) const ANY_CHAMPION: u32 = 0;
const CLIENT_SETTLE: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WarmReason {
    Lobby,
    ChampSelect,
    Reconnect,
    Idle,
    Spare,
}

impl WarmReason {
    pub(super) fn waits(self) -> bool {
        matches!(self, Self::Idle | Self::Spare)
    }
}

pub(crate) fn settle_left(reason: WarmReason, connected_for: Duration) -> Duration {
    if reason.waits() {
        CLIENT_SETTLE.saturating_sub(connected_for)
    } else {
        Duration::ZERO
    }
}

pub(crate) fn predicted_picks(state: &bullet_core::state::AppState) -> Vec<(ArmKey, WarmReason)> {
    let reason = if state.phase == GamePhase::Reconnect {
        WarmReason::Reconnect
    } else if state.phase.is_champ_select() {
        WarmReason::ChampSelect
    } else if state.phase.is_before_champ_select() {
        WarmReason::Lobby
    } else if state.phase == GamePhase::None {
        WarmReason::Idle
    } else {
        return Vec::new();
    };
    let tft = state
        .queue
        .as_ref()
        .is_some_and(bullet_core::state::QueueInfo::is_tft);
    if !state.lcu_connected || tft {
        return Vec::new();
    }
    if matches!(wanted_skin_when(state, true), WantedSkin::Skin(_)) {
        return Vec::new();
    }
    let (party, _) = party_skins(state);
    let party = bullet_core::party::party_fingerprint(&party);
    let custom = |champ_id: u32| state.mods.skin.contains_key(&champ_id);
    let key_of = |champ_id: u32, entry_id: Option<u32>| {
        build_key(champ_id, entry_id, &state.mods, None, party)
    };
    let idle_key = |champ_id: u32| build_key(champ_id, None, &state.mods, None, 0);
    let hovered = state
        .hovered_skin
        .as_ref()
        .filter(|_| reason == WarmReason::ChampSelect);
    let target = state
        .overlay_target
        .as_ref()
        .or(hovered)
        .map(|target| (target.champion_id, target.package_entry_id()))
        .filter(|(champ_id, _)| !is_classic(*champ_id));
    let mut picks: Vec<(ArmKey, WarmReason)> = Vec::new();
    if let Some((champ_id, entry_id)) = target.filter(|_| reason != WarmReason::Idle) {
        let entry_id = Some(entry_id)
            .filter(|entry_id| !bullet_core::selection::is_base_skin(*entry_id, champ_id));
        picks.extend(key_of(champ_id, entry_id).map(|key| (key, reason)));
    }
    if reason == WarmReason::Reconnect {
        return picks;
    }
    let looked_at = target
        .map(|(champ_id, _)| champ_id)
        .filter(|champ_id| custom(*champ_id) && !is_classic(*champ_id));
    if looked_at.is_none() {
        plan_globals(&mut picks, &state.mods);
    }
    let mut idle = 0usize;
    for champ_id in looked_at.into_iter().chain(state.mods.skin.keys().copied()) {
        if idle == IDLE_CHAMPIONS {
            break;
        }
        let Some(key) = idle_key(champ_id).filter(|_| !is_classic(champ_id)) else {
            continue;
        };
        if !picks.iter().any(|(seen, _)| seen.champ_id == champ_id) {
            picks.push((key, WarmReason::Idle));
            idle += 1;
        }
        if looked_at == Some(champ_id) {
            plan_globals(&mut picks, &state.mods);
        }
    }
    picks
}

fn plan_globals(picks: &mut Vec<(ArmKey, WarmReason)>, mods: &bullet_core::mods::ModSelection) {
    let Some(key) = build_key(ANY_CHAMPION, None, mods, None, 0) else {
        return;
    };
    if !picks.iter().any(|(seen, _)| same_build(seen, &key)) {
        picks.push((key, WarmReason::Idle));
    }
}

pub(super) fn same_build(a: &ArmKey, b: &ArmKey) -> bool {
    a == b
        || a.entry_id.is_none()
            && !is_classic(a.champ_id)
            && !is_classic(b.champ_id)
            && *a
                == ArmKey {
                    champ_id: a.champ_id,
                    ..*b
                }
}

fn remember(keys: &mut Vec<ArmKey>, key: ArmKey) {
    if keys.contains(&key) {
        return;
    }
    if keys.len() == REMEMBERED {
        keys.remove(0);
    }
    keys.push(key);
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
    cancelled: bool,
    queued: Option<ArmKey>,
    warmed: Vec<ArmKey>,
    spared: Vec<ArmKey>,
    given_up: Vec<ArmKey>,
}

impl WarmTracker {
    pub(crate) fn next_of(&self, picks: &[(ArmKey, WarmReason)]) -> Option<(ArmKey, WarmReason)> {
        picks
            .iter()
            .find(|(key, reason)| {
                !self.warmed.contains(key)
                    && !self.given_up.contains(key)
                    && !(*reason == WarmReason::Spare && self.spared.contains(key))
            })
            .or_else(|| {
                picks
                    .first()
                    .filter(|(key, reason)| !reason.waits() && self.warmed.contains(key))
            })
            .copied()
    }

    pub(crate) fn gave_up(&mut self, key: ArmKey) {
        remember(&mut self.given_up, key);
    }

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
        self.cancelled |= step.cancel_running;
        let Some(key) = wanted else {
            return step;
        };
        if self.warmed.contains(&key) {
            step.skipped = Some(key);
        } else if self.running.is_some() && (self.cancelled || self.running != Some(key)) {
            self.queued = Some(key);
        } else if self.running.is_none() {
            self.running = Some(key);
            step.start = Some(key);
        }
        step
    }

    pub(crate) fn finished(&mut self, key: ArmKey, warmed: bool) -> Option<ArmKey> {
        let cancelled = self.running == Some(key) && self.cancelled;
        if self.running == Some(key) {
            self.running = None;
            self.cancelled = false;
        }
        if warmed && !cancelled {
            remember(&mut self.warmed, key);
        }
        let next = self
            .queued
            .take()
            .filter(|next| !self.warmed.contains(next))?;
        self.running = Some(next);
        Some(next)
    }

    pub(crate) fn finished_spare(&mut self, key: ArmKey, planned: bool) -> Option<ArmKey> {
        if planned && !(self.running == Some(key) && self.cancelled) {
            remember(&mut self.spared, key);
        }
        if self.seen == Some(key) {
            self.seen = None;
        }
        self.finished(key, false)
    }

    pub(crate) fn retry_later(&mut self) {
        self.seen = None;
    }

    pub(crate) fn forget_warmed(&mut self) {
        self.warmed.clear();
        self.spared.clear();
        self.given_up.clear();
        self.seen = self.running.filter(|_| !self.cancelled);
    }

    pub(crate) fn plan_again(&mut self) -> bool {
        self.forget_warmed();
        self.seen = None;
        self.queued = None;
        self.cancelled = self.running.is_some();
        self.cancelled
    }

    pub(crate) fn stop(&mut self) -> bool {
        self.queued = None;
        self.given_up.clear();
        self.seen = None;
        self.running.is_some()
    }
}

impl InjectionTrigger {
    pub(crate) async fn stage_champions_ahead(&self, key: ArmKey) {
        let game_dir = self.effective_game_dir(None);
        if self.pipeline_config(game_dir.clone()).provider_kind
            != bullet_inject::provider::ProviderKind::OnDisk
        {
            return;
        }
        let champions: Vec<u32> = std::iter::once(key.champ_id)
            .chain(key.second.map(|(champion, _)| champion))
            .collect();
        let staged = tokio::task::spawn_blocking(move || {
            let game_running =
                ProcessFinder::find_any_process(&bullet_platform::game_version::GAME_EXES)
                    .ok()
                    .flatten()
                    .is_some();
            if game_running {
                return 0;
            }
            let wads: Vec<PathBuf> = champions
                .iter()
                .filter_map(|champion| {
                    bullet_classic::client_data::champion_alias(
                        &game_dir,
                        bullet_classic::builder::normalize_champion_id(*champion),
                    )
                })
                .map(|alias| {
                    game_dir
                        .join("DATA")
                        .join("FINAL")
                        .join("Champions")
                        .join(format!("{alias}.wad.client"))
                })
                .filter(|wad| wad.is_file())
                .collect();
            bullet_inject::wadalign::staging::stage_missing(&game_dir, &wads, &|| false)
        })
        .await;
        if let Err(e) = staged {
            warn!(error = %e, "The champion's game file was not prepared ahead; the arm prepares it itself");
        }
    }
}
