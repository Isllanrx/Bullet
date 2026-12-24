use super::*;

pub(crate) struct ArmedPatcher {
    pub(crate) overlay: bullet_inject::overlay_process::OverlayProcess,
    pub(crate) key: ArmKey,

    pub(crate) armed_before_game: bool,

    pub(crate) lcu_skin: Option<u32>,

    pub(crate) arm_id: u64,

    pub(crate) armed_at: std::time::Instant,
}

pub(crate) struct Arming<'a> {
    pub(crate) key: ArmKey,
    pub(crate) task:
        std::pin::Pin<Box<dyn std::future::Future<Output = Option<ArmedPatcher>> + Send + 'a>>,
}

pub(crate) async fn next_armed(arming: &mut Option<Arming<'_>>) -> Option<ArmedPatcher> {
    match arming {
        Some(in_flight) => in_flight.task.as_mut().await,
        None => std::future::pending().await,
    }
}

impl InjectionTrigger {
    pub(crate) async fn arm_last_second_pick(
        &self,
        pending: Option<ArmRequest>,
        armed: &mut Option<ArmedPatcher>,
        exclude: HashSet<ProcessInstance>,
    ) -> Option<Arming<'_>> {
        let request = pending?;
        if armed
            .as_ref()
            .is_some_and(|a| a.key.same_own_pick(&request.key))
        {
            let game_already_live = bullet_platform::process::ProcessFinder::find_any_process(
                &bullet_platform::game_version::GAME_EXES,
            )
            .ok()
            .flatten()
            .is_some_and(|pid| !exclude.iter().any(|p| p.0 == pid));
            if game_already_live {
                debug!(
                    entry_id = ?request.key.entry_id,
                    "Game already started while teammate pick changed; keeping the armed patcher"
                );
                return None;
            }
            info!(
                entry_id = ?request.key.entry_id,
                "Teammate pick changed in the last second before game start; fast re-arming"
            );
        }
        if !tools_ready(&self.paths) {
            return None;
        }
        info!(
            champ_id = request.key.champ_id,
            entry_id = ?request.key.entry_id,
            "The pick changed in the last second before the game; arming it now without the debounce"
        );
        if let Some(previous) = armed.take() {
            previous.overlay.shutdown().await;
        }
        Some(Arming {
            key: request.key(),
            task: Box::pin(self.arm_patcher(request, exclude)),
        })
    }

    pub(crate) async fn arm_patcher(
        &self,
        request: ArmRequest,
        exclude: HashSet<ProcessInstance>,
    ) -> Option<ArmedPatcher> {
        let key = request.key();
        let ArmKey {
            champ_id,
            entry_id,
            mods,
            second,
            lobby,
            ..
        } = key;
        let arm_id = session::next_arm_id();
        let started = std::time::Instant::now();

        info!(
            arm_id,
            champ_id,
            entry_id = ?entry_id,
            second = ?second,
            lobby,
            mods_fingerprint = mods,
            "Preparing the overlay for the chosen skin and mods, before the game starts"
        );

        let custom_skin_here = entry_id.is_none()
            && !is_classic(champ_id)
            && !lobby
            && self.state_rx.borrow().mods.skin.contains_key(&champ_id);
        let registration = async {
            match entry_id {
                Some(_) if is_classic(champ_id) => None,
                Some(_) if self.state_rx.borrow().phase == GamePhase::Reconnect => {
                    debug!(
                        champ_id,
                        entry_id = ?entry_id,
                        "Reconnect: the skin is not registered in the client"
                    );
                    None
                }
                Some(_) if lobby => {
                    self.register_in_lobby(&key.picks()).await;
                    None
                }
                Some(entry_id) => self.register_in_champ_select(champ_id, entry_id).await,
                None if custom_skin_here
                    && self.state_rx.borrow().phase != GamePhase::Reconnect =>
                {
                    self.register_in_champ_select(champ_id, champ_id * 1000)
                        .await
                }
                None => None,
            }
        };
        let staging = async {
            if (entry_id.is_some() || custom_skin_here) && !is_classic(champ_id) {
                self.stage_champions_ahead(key).await;
            }
        };
        let (armed, lcu_skin, ()) =
            tokio::join!(self.build_and_arm(key, &exclude), registration, staging);
        bullet_app::host::log_resource_sample("arm_end");
        let Some((overlay, build, provider)) = armed else {
            debug!(
                arm_id,
                total_ms = started.elapsed().as_millis(),
                "Arm attempt ended without a patcher"
            );
            return None;
        };

        let game_already_running = bullet_inject::pipeline::find_new_game(&exclude).is_some();
        let in_place = provider == bullet_inject::provider::ProviderKind::OnDisk;
        if game_already_running {
            warn!(
                arm_id,
                champ_id,
                entry_id = ?entry_id,
                provider = ?provider,
                build_ms = build.elapsed.as_millis(),
                total_ms = started.elapsed().as_millis(),
                "Patcher armed after the game process already existed; the hook may land too late for the skin to load"
            );
        } else if in_place {
            info!(
                arm_id,
                champ_id,
                entry_id = ?entry_id,
                provider = ?provider,
                lcu_skin = ?lcu_skin,
                total_ms = started.elapsed().as_millis(),
                "Patcher armed; the game will be hooked as soon as it starts"
            );
        } else {
            info!(
                arm_id,
                champ_id,
                entry_id = ?entry_id,
                provider = ?provider,
                wad_files = build.wad_files,
                bytes = build.bytes,
                lcu_skin = ?lcu_skin,
                build_ms = build.elapsed.as_millis(),
                total_ms = started.elapsed().as_millis(),
                "Patcher armed; the game will be hooked as soon as it starts"
            );
        }
        Some(ArmedPatcher {
            overlay,
            key,
            armed_before_game: !game_already_running,
            lcu_skin,
            arm_id,
            armed_at: std::time::Instant::now(),
        })
    }

    pub(crate) async fn build_and_arm(
        &self,
        key: ArmKey,
        exclude: &HashSet<ProcessInstance>,
    ) -> Option<(
        bullet_inject::overlay_process::OverlayProcess,
        bullet_inject::pipeline::OverlayBuild,
        bullet_inject::provider::ProviderKind,
    )> {
        let mods = self.collect_mods(key, true).await?;
        let game_dir = self.effective_game_dir(None);
        let config = self.pipeline_config(game_dir);
        let provider = config.provider_kind;
        let pipeline = InjectionPipeline::new(config, Some(self.state_tx.clone()));

        match pipeline.arm_excluding(&mods, exclude).await {
            Ok((overlay, build)) => Some((overlay, build, provider)),
            Err(e) => {
                warn!(
                    error = %e,
                    champ_id = key.champ_id,
                    entry_id = ?key.entry_id,
                    "Could not arm the patcher; the game-start path will retry against the running game"
                );
                None
            }
        }
    }

    pub(crate) async fn reread_selection(
        &self,
        state: &bullet_core::state::AppState,
    ) -> (Option<u32>, Option<u32>) {
        let from_state = (state.champion_id, state.selected_skin_id);

        let discovery = bullet_lcu::client::LcuClient::discover().await;
        let client = match discovery {
            Ok(client) => client,
            Err(e) => {
                warn!(error = %e, "Rule #1 re-read skipped: no LCU client; using the published state");
                return from_state;
            }
        };

        match bullet_lcu::live_selection::resolve_live_selection(&client, state.champion_id).await {
            Ok(live) => {
                if from_state != (Some(live.champion_id), Some(live.skin_id)) {
                    warn!(
                        state_champion = ?state.champion_id,
                        state_skin = ?state.selected_skin_id,
                        live_champion = live.champion_id,
                        live_skin = live.skin_id,
                        source = ?live.source,
                        "Live selection differs from the published state; the live value wins"
                    );
                } else {
                    info!(
                        champion_id = live.champion_id,
                        skin_id = live.skin_id,
                        source = ?live.source,
                        "Selection confirmed against the LCU before injecting"
                    );
                }
                (Some(live.champion_id), Some(live.skin_id))
            }
            Err(e) => {
                warn!(
                    error = %e,
                    state_champion = ?state.champion_id,
                    state_skin = ?state.selected_skin_id,
                    "Rule #1 re-read failed; falling back to the published state"
                );
                from_state
            }
        }
    }

    pub(crate) async fn register_pick(
        &self,
        key: ArmKey,
        mods: &bullet_core::mods::ModSelection,
    ) -> Option<u32> {
        match key.entry_id {
            Some(entry_id) => self.register_in_champ_select(key.champ_id, entry_id).await,
            None if mods.skin.contains_key(&key.champ_id) => {
                self.register_in_champ_select(key.champ_id, key.champ_id * 1000)
                    .await
            }
            None => None,
        }
    }

    pub(crate) async fn register_in_champ_select(
        &self,
        champ_id: u32,
        entry_id: u32,
    ) -> Option<u32> {
        let client = self.lcu_client().await?;

        let (owned_res, parent) = tokio::join!(
            client.get_owned_skin_ids(),
            parent_skin(&client, champ_id, entry_id)
        );
        let owned = match owned_res {
            Ok(owned) => owned,
            Err(e) => {
                warn!(
                    error = %e,
                    champ_id,
                    "Owned skins unavailable; registering the base skin"
                );
                std::collections::HashSet::new()
            }
        };

        let party_active = {
            let st = self.state_rx.borrow();
            st.party_share && !st.party_peers.is_empty()
        };
        let effective_parent = if party_active && !owned.contains(&entry_id) {
            None
        } else {
            parent
        };
        let skin_id = bullet_lcu::skin_registration::skin_to_register(
            champ_id,
            entry_id,
            effective_parent,
            &owned,
        );
        info!(
            champ_id,
            entry_id,
            parent = ?parent,
            skin_id,
            owned = skin_id == entry_id,
            owned_skins = owned.len(),
            "Registering the skin in champ select"
        );

        match bullet_lcu::skin_registration::register_skin(&client, skin_id).await {
            bullet_lcu::skin_registration::RegistrationOutcome::Verified { .. } => Some(skin_id),
            _ => None,
        }
    }

    pub(crate) async fn register_in_lobby(&self, picks: &[(u32, u32)]) {
        let Some(client) = self.lcu_client().await else {
            return;
        };
        let owned = match client.get_owned_skin_ids().await {
            Ok(owned) => owned,
            Err(e) => {
                warn!(error = %e, "Owned skins unavailable; registering the base skins in the lobby");
                std::collections::HashSet::new()
            }
        };
        let mut skins: Vec<(u32, u32)> = Vec::with_capacity(picks.len());
        for &(champ_id, entry_id) in picks {
            let parent = parent_skin(&client, champ_id, entry_id).await;
            skins.push((
                champ_id,
                bullet_lcu::skin_registration::skin_to_register(champ_id, entry_id, parent, &owned),
            ));
        }
        if let Err(e) = client.set_lobby_slot_skins(&skins).await {
            warn!(error = %e, skins = ?skins, "Could not register the skins in the lobby slots");
        }
    }

    pub(crate) async fn lcu_client(&self) -> Option<bullet_lcu::client::LcuClient> {
        bullet_lcu::client::LcuClient::discover()
            .await
            .inspect_err(|e| warn!(error = %e, "No LCU client; the skin cannot be registered in champ select"))
            .ok()
    }

    pub(crate) async fn release(armed: Option<ArmedPatcher>) {
        if let Some(armed) = armed {
            armed.overlay.shutdown().await;
        }
    }
}

async fn parent_skin(
    client: &bullet_lcu::client::LcuClient,
    champ_id: u32,
    entry_id: u32,
) -> Option<u32> {
    if bullet_core::selection::is_base_skin(entry_id, champ_id) {
        return None;
    }
    client
        .get_champion_assets(champ_id)
        .await
        .inspect_err(|e| {
            debug!(
                champ_id,
                entry_id,
                error = %e,
                "Champion assets unavailable; the parent skin of the entry is not checked"
            );
        })
        .ok()?
        .base_skin_of(entry_id)
}
