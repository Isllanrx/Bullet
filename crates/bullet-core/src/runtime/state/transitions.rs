use tracing::{debug, info, warn};

use super::{InjectionStatus, StateSender, reset_match, starts_new_match};
use crate::{
    mods::ModSelection,
    overlay::OverlayTarget,
    party::{PartyPeer, PartyRequest, PartyStatus},
    phase::GamePhase,
    selection::ChampionId,
    tft::TftLoadout,
};

fn injection_kind(status: &InjectionStatus) -> &'static str {
    match status {
        InjectionStatus::Idle => "idle",
        InjectionStatus::Pending => "pending",
        InjectionStatus::Confirmed => "confirmed",
        InjectionStatus::Unconfirmed => "unconfirmed",
        InjectionStatus::Failed { .. } => "failed",
        InjectionStatus::PatcherExited { .. } => "patcher_exited",
    }
}

fn party_kind(status: &PartyStatus) -> &'static str {
    match status {
        PartyStatus::Off => "off",
        PartyStatus::Unavailable { .. } => "unavailable",
        PartyStatus::Connecting => "connecting",
        PartyStatus::Connected { .. } => "connected",
        PartyStatus::Error { .. } => "error",
    }
}

fn tft_swaps(loadout: &TftLoadout) -> usize {
    [
        loadout.tactician.is_some(),
        loadout.boom.is_some(),
        loadout.portal.is_some(),
        loadout.arena.is_some(),
    ]
    .into_iter()
    .filter(|present| *present)
    .count()
}

pub fn set_overlay_target(tx: &StateSender, target: OverlayTarget) {
    let mut changed = false;
    tx.send_modify(|state| {
        if let Some(lobby) = state.lobby.as_mut() {
            lobby.remember(&target);
        }
        changed = state.overlay_target.as_ref() != Some(&target);
        state.overlay_target = Some(target.clone());
    });
    if changed {
        debug!(
            champion_id = target.champion_id,
            skin_id = target.skin_id,
            chroma_id = ?target.chroma_id,
            "Overlay target set"
        );
    }
}

pub fn clear_overlay_target(tx: &StateSender) {
    let mut cleared = None;
    tx.send_modify(|state| {
        if let (Some(lobby), Some(champion)) = (state.lobby.as_mut(), state.champion_id) {
            lobby.forget(champion);
        }
        cleared = state.overlay_target.take();
    });
    if let Some(target) = cleared {
        debug!(
            champion_id = target.champion_id,
            skin_id = target.skin_id,
            "Overlay target cleared"
        );
    }
}

pub fn set_mod_selection(tx: &StateSender, selection: ModSelection) {
    let changed = tx.send_if_modified(|state| {
        if state.mods == selection {
            return false;
        }
        state.mods = selection.clone();
        true
    });
    if changed {
        debug!(
            skins = selection.skin.len(),
            map = selection.map.is_some(),
            font = selection.font.is_some(),
            announcer = selection.announcer.is_some(),
            others = selection.others.len(),
            "Mod selection changed"
        );
    }
}

pub fn set_party_status(tx: &StateSender, status: PartyStatus) {
    let mut previous = None;
    tx.send_if_modified(|state| {
        if state.party_status == status {
            return false;
        }
        previous = Some(std::mem::replace(&mut state.party_status, status.clone()));
        true
    });
    if let Some(from) = previous {
        let members = match status {
            PartyStatus::Connected { members } => Some(members),
            _ => None,
        };
        debug!(
            from = party_kind(&from),
            to = party_kind(&status),
            members = ?members,
            "Party status changed"
        );
    }
}

pub fn set_party_hosting(tx: &StateSender, hosting: bool) {
    let changed = tx.send_if_modified(|state| {
        if state.party_hosting == hosting {
            return false;
        }
        state.party_hosting = hosting;
        true
    });
    if changed {
        debug!(hosting, "Party hosting changed");
    }
}

pub fn set_party_peers(tx: &StateSender, peers: Vec<PartyPeer>) {
    let count = peers.len();
    let changed = tx.send_if_modified(|state| {
        if state.party_peers == peers {
            return false;
        }
        state.party_peers = peers;
        true
    });
    if changed {
        debug!(peers = count, "Party peers changed");
    }
}

pub fn set_party_share(tx: &StateSender, share: bool) {
    let changed = tx.send_if_modified(|state| {
        if state.party_share == share {
            return false;
        }
        state.party_share = share;
        if !share {
            state.party_peers.clear();
            state.party_removed.clear();
        }
        true
    });
    if changed {
        debug!(share, "Party sharing changed");
    }
}

pub fn set_party_member_removed(tx: &StateSender, puuid: &str, removed: bool) {
    let changed = tx.send_if_modified(|state| {
        if removed {
            state.party_removed.insert(puuid.to_owned())
        } else {
            state.party_removed.remove(puuid)
        }
    });
    if changed {
        debug!(removed, "Party member picks changed");
    }
}

pub fn request_party(tx: &StateSender, request: PartyRequest) {
    tx.send_if_modified(|state| state.party_request.replace(request) != Some(request));
}

pub fn take_party_request(tx: &StateSender) -> Option<PartyRequest> {
    let mut taken = None;
    tx.send_if_modified(|state| {
        taken = state.party_request.take();
        taken.is_some()
    });
    taken
}

pub fn set_injection_status(tx: &StateSender, status: InjectionStatus) {
    let mut previous = None;
    tx.send_modify(|state| {
        if state.injection != status {
            previous = Some(std::mem::replace(&mut state.injection, status.clone()));
        }
    });
    let Some(from) = previous else {
        return;
    };
    match &status {
        InjectionStatus::Failed { error } => warn!(
            from = injection_kind(&from),
            error = %error,
            "Injection status changed to failed"
        ),
        _ => info!(
            from = injection_kind(&from),
            to = ?status,
            "Injection status changed"
        ),
    }
}

pub fn set_hovered_champion(tx: &StateSender, champion: Option<ChampionId>) {
    tx.send_if_modified(|state| {
        let changed = state.hovered_champion != champion;
        state.hovered_champion = champion;
        changed
    });
}

pub fn set_hovered_skin(tx: &StateSender, skin: Option<OverlayTarget>) {
    tx.send_if_modified(|state| {
        let changed = state.hovered_skin != skin;
        if changed {
            state.hovered_skin = skin;
        }
        changed
    });
}

pub fn set_game_expected_by(tx: &StateSender, moment: std::time::Instant) {
    tx.send_modify(|state| state.game_expected_by = Some(moment));
}

pub fn clear_for_new_game(tx: &StateSender) {
    let mut from = GamePhase::None;
    tx.send_modify(|state| {
        from = state.phase;
        state.lobby = None;
        state.lobby_party = None;
        reset_match(state);
        state.phase = GamePhase::None;
    });
    debug!(from = ?from, "Match state cleared for a new game");
}

pub fn set_phase(tx: &StateSender, phase: GamePhase) {
    let mut changed_from = None;
    tx.send_modify(|state| {
        let keeps_lobby_picks = state.lobby.is_some()
            && state.phase.is_before_champ_select()
            && (phase.is_before_champ_select() || phase.is_champ_select());
        if starts_new_match(state.phase, phase) && !keeps_lobby_picks {
            if let Some(target) = &state.overlay_target {
                info!(
                    from = ?state.phase,
                    to = ?phase,
                    champion_id = target.champion_id,
                    skin_id = target.skin_id,
                    "New match: the skin chosen for the previous one was cleared"
                );
            }
            reset_match(state);
        }
        if state.phase != phase {
            changed_from = Some(state.phase);
        }
        state.phase = phase;
    });
    if let Some(from) = changed_from {
        let reported = match LAST_REPORTED_PHASE.lock() {
            Ok(mut last) => {
                let reported = is_reported_phase_change(*last, phase);
                if reported {
                    *last = phase;
                }
                reported
            }
            Err(_) => true,
        };
        if reported {
            info!(from = ?from, to = ?phase, "Game phase changed");
        } else {
            debug!(from = ?from, to = ?phase, "Game phase changed");
        }
    }
}

static LAST_REPORTED_PHASE: std::sync::Mutex<GamePhase> = std::sync::Mutex::new(GamePhase::None);

fn is_reported_phase_change(last_reported: GamePhase, to: GamePhase) -> bool {
    to != GamePhase::None && to != last_reported
}

pub fn set_lcu_connected(tx: &StateSender, connected: bool) {
    let mut changed = false;
    tx.send_modify(|s| {
        changed = s.lcu_connected != connected;
        s.lcu_connected = connected;
    });
    if changed {
        debug!(connected, "LCU connected flag changed");
    }
}

pub fn set_tft_loadout(tx: &StateSender, loadout: TftLoadout) {
    let offered = tft_swaps(&loadout);
    let norm = loadout.normalized();
    let kept = tft_swaps(&norm);
    if kept < offered {
        debug!(
            offered,
            kept,
            dropped = offered - kept,
            "TFT loadout swaps dropped as invalid"
        );
    }
    tx.send_modify(|s| s.tft_loadout = norm);
}

#[cfg(test)]
mod phase_report_tests {
    use super::{GamePhase, is_reported_phase_change};

    #[test]
    fn test_a_flapping_end_of_match_is_reported_once() {
        let mut last = GamePhase::InProgress;
        let mut reported = Vec::new();
        for to in [
            GamePhase::TerminatedInError,
            GamePhase::None,
            GamePhase::TerminatedInError,
            GamePhase::None,
            GamePhase::Lobby,
        ] {
            if is_reported_phase_change(last, to) {
                last = to;
                reported.push(to);
            }
        }
        assert_eq!(reported, [GamePhase::TerminatedInError, GamePhase::Lobby]);
    }
}
