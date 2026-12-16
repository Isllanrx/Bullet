use bullet_core::phase::GamePhase;
use bullet_core::state::set_phase;
use tracing::{debug, info, warn};

use super::LcuObserver;
use crate::champ_select::apply_session_to_state;
use crate::client::LcuClient;
use crate::error::LcuError;

impl LcuObserver {
    pub(super) async fn sync_initial_state(&self, rest_client: &LcuClient) -> Option<GamePhase> {
        match rest_client.get_current_summoner().await {
            Ok(summoner) => {
                let puuid = (!summoner.puuid.is_empty()).then(|| summoner.puuid.clone());
                bullet_core::state::set_local_summoner(
                    &self.state_tx,
                    puuid.clone(),
                    summoner.best_name(),
                );
                if let Some(puuid) = puuid {
                    debug!("Current summoner identified on LCU connect");
                    let current_team = self.state_tx.borrow().team.clone();
                    bullet_core::state::set_team(&self.state_tx, Some(puuid), current_team);
                } else {
                    warn!("The client returned the current summoner without an id");
                }
            }
            Err(e) => {
                if unread_summoner_is_degradation(self.state_tx.borrow().local_puuid.is_some()) {
                    warn!(error = %e, "Could not read the current summoner on LCU connect; the local player stays unknown until the next client connection");
                } else {
                    debug!(error = %e, "Current summoner not served yet on LCU connect; keeping the known one");
                }
            }
        }

        let initial_phase = match rest_client.get_gameflow_phase().await {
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

pub(super) fn unread_summoner_is_degradation(local_player_known: bool) -> bool {
    !local_player_known
}
