use bullet_core::phase::GamePhase;
use bullet_core::state::set_phase;
use tracing::{debug, info, warn};

use super::LcuObserver;
use super::held::{HeldMatch, belongs_to_a_match};
use crate::champ_select::apply_session_to_state;
use crate::client::LcuClient;
use crate::error::LcuError;

impl LcuObserver {
    pub(super) async fn sync_initial_state(
        &self,
        rest_client: &LcuClient,
        held: &mut HeldMatch,
    ) -> Option<GamePhase> {
        let phase_read = rest_client.get_gameflow_phase().await;
        let phase = phase_read.as_ref().ok().copied();
        let match_id = if phase.is_none_or(belongs_to_a_match) {
            read_match_id(rest_client).await
        } else {
            None
        };
        held.reconnected(&self.state_tx, phase, match_id);

        if let Err(e) = self.learn_local_player(rest_client).await {
            if unread_summoner_is_degradation(self.state_tx.borrow().local_puuid.is_some()) {
                warn!(error = %e, "Could not read the current summoner on LCU connect; it is asked for again on the next client event");
            } else {
                debug!(error = %e, "Current summoner not served yet on LCU connect; keeping the known one");
            }
        }

        let initial_phase = match phase_read {
            Ok(phase) => phase,
            Err(e) => {
                warn!(error = %e, "Could not sync the initial gameflow phase; the state may be stale until the next client event");
                return None;
            }
        };
        debug!(phase = ?initial_phase, "Initial LCU gameflow phase synced");
        set_phase(&self.state_tx, initial_phase);

        if matches!(
            initial_phase,
            GamePhase::Lobby | GamePhase::Matchmaking | GamePhase::ReadyCheck
        ) {
            match rest_client.get_lobby().await {
                Ok(lobby) => crate::lobby::apply_lobby_to_state(&self.state_tx, lobby.as_ref()),
                Err(e) => warn!(error = %e, "Could not read the lobby on connect"),
            }
        }

        if initial_phase == GamePhase::ChampSelect {
            match rest_client.get_champ_select_session().await {
                Ok(session) => {
                    info!("Initial champ select session populated");
                    apply_session_to_state(&self.state_tx, &session);
                }
                Err(e) => {
                    warn!(error = %e, "Could not read the champ select session on connect")
                }
            }
        }

        if matches!(
            initial_phase,
            GamePhase::Reconnect | GamePhase::InProgress | GamePhase::GameStart
        ) && let Err(e) = self.sync_live_game_selection(rest_client).await
        {
            if matches!(initial_phase, GamePhase::Reconnect | GamePhase::InProgress) {
                warn!(error = %e, phase = ?initial_phase, "Live match champion unavailable from the LCU gameflow session");
            } else {
                debug!(error = %e, phase = ?initial_phase, "Live match champion unavailable from the LCU gameflow session");
            }
        }
        Some(initial_phase)
    }

    async fn learn_local_player(&self, rest_client: &LcuClient) -> Result<(), LcuError> {
        let summoner = rest_client.get_current_summoner().await?;
        let puuid = (!summoner.puuid.is_empty()).then(|| summoner.puuid.clone());
        bullet_core::state::set_local_summoner(&self.state_tx, puuid.clone(), summoner.best_name());
        if let Some(puuid) = puuid {
            debug!("Current summoner identified");
            let current_team = self.state_tx.borrow().team.clone();
            bullet_core::state::set_team(&self.state_tx, Some(puuid), current_team);
        } else {
            warn!("The client returned the current summoner without an id");
        }
        Ok(())
    }

    pub(super) async fn after_event(
        &self,
        rest_client: &LcuClient,
        held: &mut HeldMatch,
        live_sync_failures: &mut u32,
    ) {
        let (phase, champion_known, player_known) = {
            let state = self.state_tx.borrow();
            (
                state.phase,
                state.champion_id.is_some(),
                state.local_puuid.is_some(),
            )
        };
        if !player_known
            && !phase.is_champ_select()
            && let Err(e) = self.learn_local_player(rest_client).await
        {
            debug!(error = %e, "Current summoner still not served by the client");
        }
        if held.needs_match_id(phase) {
            held.learned(read_match_id(rest_client).await);
        }
        if phase == GamePhase::Reconnect
            && !champion_known
            && let Err(e) = self.sync_live_game_selection(rest_client).await
        {
            *live_sync_failures += 1;
            if *live_sync_failures == 1 {
                warn!(error = %e, "Live match champion unavailable during reconnect; retrying on the next client event");
            } else {
                debug!(error = %e, attempt = *live_sync_failures, "Live match champion still unavailable during reconnect");
            }
        }
    }

    pub(super) async fn sync_live_game_selection(
        &self,
        rest_client: &LcuClient,
    ) -> Result<(), LcuError> {
        let known_champion = self.state_tx.borrow().champion_id;
        let live =
            crate::live_selection::resolve_live_selection(rest_client, known_champion).await?;
        info!(
            champion_id = live.champion_id,
            skin_id = live.skin_id,
            source = ?live.source,
            "Live match champion recovered from LCU gameflow session"
        );
        bullet_core::state::set_champion(&self.state_tx, live.champion_id);
        if live.skin_id != 0 {
            bullet_core::state::set_selected_skin(&self.state_tx, live.skin_id);
        }
        Ok(())
    }
}

async fn read_match_id(rest_client: &LcuClient) -> Option<u64> {
    match rest_client.get_gameflow_session().await {
        Ok(session) => Some(session.game_data.game_id).filter(|id| *id != 0),
        Err(e) => {
            debug!(error = %e, "Match id unavailable from the gameflow session");
            None
        }
    }
}

pub(super) fn unread_summoner_is_degradation(local_player_known: bool) -> bool {
    !local_player_known
}
