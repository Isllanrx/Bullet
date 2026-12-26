use super::*;

impl InjectionTrigger {
    pub async fn run(&self, token: CancellationToken) {
        let mut state_rx = self.state_rx.clone();
        let mut flags = session::SessionFlags::default();
        let mut active_overlay: Option<bullet_inject::overlay_process::OverlayProcess> = None;
        let mut armed: Option<ArmedPatcher> = None;
        let mut arming: Option<Arming<'_>> = None;
        let mut pending_arm: Option<ArmRequest> = None;
        let mut ltf_warmed = false;
        let prewarm_slot = support::MapPrewarmSlot::default();
        let mut last_repair_epoch = bullet_app::control_panel::repair_epoch();
        let mut elevated_guard = support::ElevatedLeagueGuard::default();
        let mut leftover_games = LeftoverGames::default();
        let mut ahead = warm::Ahead::new();
        let mut current_match: Option<session::MatchClock> = None;
        let mut live_restore = live_restore::LiveRestoreTracker::new();
        let mut helpers = bullet_core::supervisor::Supervisor::new(token.child_token());
        bullet_app::full_load::wait_open(&token).await;

        info!(
            tools = %self.paths.tools_dir.display(),
            library = %self.paths.library_dir.display(),
            game = %self.paths.game_dir.display(),
            "Injection supervisor initialized"
        );

        while !token.is_cancelled() {
            let arm_at = pending_arm.as_ref().map(|request| request.due);
            let restore_at = live_restore.due();

            tokio::select! {
                _ = token.cancelled() => break,

                () = live_restore::wait_until(arm_at) => {
                    if let Some(request) = pending_arm.take() {

                        if !tools_ready(&self.paths) {
                            if !flags.tools_missing_reported {
                                flags.tools_missing_reported = true;
                                warn!(
                                    tools = %self.paths.tools_dir.display(),
                                    entry_id = ?request.key.entry_id,
                                    "Injection tools missing; this pick will not be injected and the client selection is left alone"
                                );
                            }
                            continue;
                        }

                        if !bullet_platform::preferences::INJECTION.is_enabled() {
                            debug!(
                                entry_id = ?request.key.entry_id,
                                "Skin injection is turned off; the pending patcher build is dropped"
                            );
                            continue;
                        }

                        if let Some(superseded) = arming.take() {
                            info!(
                                superseded_entry = ?superseded.key.entry_id,
                                entry_id = ?request.key.entry_id,
                                "Selection changed while the patcher was being built; abandoning that build"
                            );
                        }

                        if let Some(previous) = armed.take() {
                            info!(
                                previous_entry = ?previous.key.entry_id,
                                entry_id = ?request.key.entry_id,
                                "Selection changed; restarting the patcher for the new skin"
                            );
                            self.cleanups.start(None, Some(previous), "selection_changed");
                        }
                        if let Some(running) = active_overlay.take() {
                            live_restore.cancel();
                            info!(
                                entry_id = ?request.key.entry_id,
                                "A new pick arrived; stopping the patcher that served the previous one"
                            );
                            self.cleanups.start(Some(running), None, "new_pick");
                        }
                        ahead.stop(Some(request.key())).await;
                        let exclude = leftover_games.leftovers();
                        arming = Some(Arming {
                            key: request.key(),
                            task: Box::pin(self.arm_patcher(request, exclude)),
                        });
                    }
                }

                result = next_armed(&mut arming) => {
                    if let (None, Some(finished)) = (&result, arming.take()) {
                        warn!(
                            champ_id = finished.key.champ_id,
                            entry_id = ?finished.key.entry_id,
                            "The patcher could not be armed; this pick is not retried until the selection changes, and the game-start path will build against the running game"
                        );
                        flags.failed_arm = Some(finished.key);
                    }
                    arming = None;
                    armed = result;
                    flags.lcu_divergence_seen = None;
                }

                done = ahead.next_done() => {
                    let busy = flags.injected || armed.is_some() || arming.is_some();
                    let busy = busy || pending_arm.is_some() || active_overlay.is_some() || self.cleanups.pending();
                    self.warm_finished(&mut ahead, done, busy);
                }
                () = self.cleanups.ended() => state_rx.mark_changed(),
                () = live_restore::wait_until(restore_at) => live_restore.fire(&mut active_overlay, &mut helpers),

                res = state_rx.changed() => {
                    if res.is_err() {
                        break;
                    }

                    let state = state_rx.borrow().clone();
                    elevated_guard.observe(&state);
                    self.update_wad_prefetch(&state, &mut ahead.prefetch);

                    if bullet_inject::provider::LTK_ENABLED
                        && !ltf_warmed
                        && state.lcu_connected
                        && tools_ready(&self.paths)
                    {
                        ltf_warmed = true;
                        let game_dir = self.effective_game_dir(None);
                        if self.pipeline_config(game_dir).provider_kind
                            == bullet_inject::provider::ProviderKind::Ltf
                        {
                            let dirs = self.ltf_tools_dirs();
                            helpers.spawn_oneshot("ltf-warmup", move |_| async move {
                                bullet_inject::ltf::warmup_bridge(&dirs).await;
                            });
                        }
                    }

                    let current_repair_epoch = bullet_app::control_panel::repair_epoch();
                    if current_repair_epoch != last_repair_epoch {
                        last_repair_epoch = current_repair_epoch;
                        prewarm_slot.invalidate();
                        ahead.plan_again();
                    }
                    if state.lcu_connected
                        && state.phase.is_between_matches()
                        && !arms_in_lobby(&state)
                        && tools_ready(&self.paths)
                        && bullet_platform::preferences::INJECTION.is_enabled()
                    {
                        if let Some(fp) = support::map_prewarm_fingerprint(&state.mods) {
                            self.spawn_map_prewarm(&state.mods, fp, &prewarm_slot, &mut helpers);
                        } else {
                            prewarm_slot.invalidate();
                        }
                    }

                    if !bullet_platform::preferences::INJECTION.is_enabled() {
                        if let Some(overlay) = active_overlay.take() {
                            live_restore.cancel();
                            info!(phase = ?state.phase, "Skin injection turned off; stopping the running patcher so a reconnect loads the game's own files");
                            self.cleanups.start(Some(overlay), None, "injection_off");
                        }
                    }

                    if state.phase == GamePhase::Reconnect {
                        flags.failed_arm = None;
                        if flags.injected {
                            live_restore.cancel();
                            flags.injected = false;
                            pending_arm = None;
                            flags.lcu_divergence_seen = None;
                            let wanted = wanted_skin_when(&state, bullet_platform::preferences::INJECTION.is_enabled());
                            let arm_id = session::match_arm_id(current_match.as_ref());
                            (armed, active_overlay) = resume_for_reconnect(active_overlay.take(), wanted, arm_id, &self.cleanups);
                            info!(kept = ?armed.as_ref().map(|a| a.key.entry_id), "Game left for the reconnect screen; the skin can be changed before reconnecting");
                        }
                    }

                    if flags.injected
                        && !state.phase.is_in_game()
                        && !matches!(state.phase, GamePhase::WaitingForStats | GamePhase::PreEndOfGame)
                    {
                        live_restore.cancel();
                        session::end_match(&mut current_match, state.phase, active_overlay.is_some());
                        leftover_games.record_running();
                        flags.reset();
                        pending_arm = None;
                        self.cleanups.start(active_overlay.take(), armed.take(), "match_ended");
                        set_injection_status(&self.state_tx, InjectionStatus::Idle);
                    }

                    let reconnecting = state.phase == GamePhase::Reconnect;
                    if state.phase.is_in_game() && !reconnecting && !flags.injected {
                        flags.injected = true;
                        let last_second = pending_arm.take();

                        if !bullet_platform::preferences::INJECTION.is_enabled() {
                            if let Some(abandoned) = arming.take() {
                                info!(entry_id = ?abandoned.key.entry_id, "Skin injection turned off; abandoning the patcher build");
                            }
                            self.cleanups.start(None, armed.take(), "injection_off");
                            info!(phase = ?state.phase, "Game started with skin injection turned off; nothing is injected this match");
                            continue;
                        }

                        if arming.is_none() {
                            ahead.stop(last_second.as_ref().map(ArmRequest::key)).await;
                            let exclude = leftover_games.leftovers();
                            arming = self.arm_last_second_pick(last_second, &mut armed, exclude);
                        }
                        if let Some(in_flight) = arming.take() {
                            warn!(champ_id = in_flight.key.champ_id, entry_id = ?in_flight.key.entry_id, "Game started before the patcher was armed; the skin will likely not load in this game process. Finishing the build for a reconnect");
                            let entry_id = in_flight.key.entry_id;
                            let mut phase_rx = state_rx.clone();
                            armed = tokio::select! {
                                _ = token.cancelled() => None,
                                result = in_flight.task => result,
                                () = self.cleanups.held_by_game() => None,
                                () = match_ended(&mut phase_rx) => {
                                    info!(entry_id = ?entry_id, "Reconnect build abandoned: the match ended");
                                    continue;
                                }
                            };
                            if token.is_cancelled() {
                                break;
                            }
                        }

                        if armed.is_none() && !tools_ready(&self.paths) {
                            if !flags.tools_missing_reported {
                                flags.tools_missing_reported = true;
                                warn!(
                                    tools = %self.paths.tools_dir.display(),
                                    "Game started without the injection tools; nothing is injected this match"
                                );
                            }
                            continue;
                        }
                        session::begin_match(&mut current_match, armed.as_ref(), state.phase);
                        bullet_app::full_load::record_play(&self.paths.state_dir, &state);
                        let exclude = leftover_games.leftovers();
                        active_overlay = self
                            .handle_game_start(&state, armed.take(), &exclude, &token)
                            .await;
                        live_restore.arm_for_match(active_overlay.as_ref());
                        leftover_games.record_running();
                    } else if (state.phase.is_champ_select() || arms_in_lobby(&state) || reconnecting) && !flags.injected {
                        let injection_enabled = bullet_platform::preferences::INJECTION.is_enabled();
                        if !injection_enabled && !flags.injection_off_reported {
                            flags.injection_off_reported = true;
                            info!("Skin injection is turned off; this pick will not be injected");
                        }
                        let mut wanted = wanted_skin_when(&state, injection_enabled);
                        note_wanted(&mut flags.last_wanted, wanted, state.phase);
                        if flags.failed_arm.is_some_and(|failed| match wanted {
                            WantedSkin::Nothing => true,
                            WantedSkin::Skin(key) => key != failed,
                            WantedSkin::Unknown => false,
                        }) {
                            flags.failed_arm = None;
                        }

                        let mut adopted = false;
                        if let (Some(patcher), WantedSkin::Skin(key)) = (armed.as_mut(), wanted) {
                            match lobby_arm_in_champ_select(&state, patcher.key, key) {
                                LobbyArm::Unrelated => {}
                                LobbyArm::Waiting => wanted = WantedSkin::Skin(patcher.key),
                                LobbyArm::Confirmed => {
                                    self.adopt_lobby_arm(patcher, key, &state.mods).await;
                                    flags.lcu_divergence_seen = None;
                                    adopted = true;
                                }
                            }
                        }
                        if armed.as_ref().is_some_and(|a| should_disarm(wanted, a.key)) {
                            if let Some(stale) = armed.take() {
                                info!(
                                    armed_entry = ?stale.key.entry_id,
                                    wanted = ?wanted,
                                    "Selection no longer matches the armed patcher; disarming it"
                                );
                                self.cleanups.start(None, Some(stale), "disarmed");
                            }
                        }
                        if arming.as_ref().is_some_and(|a| should_disarm(wanted, a.key)) {
                            if let Some(stale) = arming.take() {
                                info!(
                                    building_entry = ?stale.key.entry_id,
                                    wanted = ?wanted,
                                    "Selection no longer matches the patcher being built; abandoning that build"
                                );
                            }
                        }

                        let divergence = armed.as_ref().filter(|a| !a.key.lobby && !adopted).and_then(|a| {
                            let registered = a.lcu_skin?;
                            let live = state.selected_skin_id?;
                            (live != registered && flags.lcu_divergence_seen != Some(live))
                                .then_some((a.key, registered, live))
                        });
                        if let Some((key, registered, live)) = divergence {
                            flags.lcu_divergence_seen = Some(live);
                            info!(
                                registered,
                                live,
                                "Client skin selection moved away from the registered skin; registering it again"
                            );
                            let again = self.register_pick(key, &state.mods).await;
                            if let Some(patcher) = armed.as_mut() {
                                patcher.lcu_skin = again;
                            }
                        }

                        let current = armed.as_ref().map(|a| a.key).or_else(|| arming.as_ref().map(|a| a.key));
                        match arm_decision(wanted, current) {
                            ArmDecision::Settled => pending_arm = None,
                            ArmDecision::Schedule(request) if flags.failed_arm == Some(request.key) => {
                                if pending_arm.take().is_some() {
                                    debug!(entry_id = ?request.key.entry_id, "Same pick already failed to arm; not scheduling it again");
                                }
                            }
                            ArmDecision::Schedule(mut request) => {
                                if reconnecting {
                                    request.due = tokio::time::Instant::now()
                                        + support::RECONNECT_ARM_DEBOUNCE;
                                }
                                let already_queued = pending_arm
                                    .as_ref()
                                    .is_some_and(|queued| queued.key() == request.key());
                                if !already_queued {
                                    info!(
                                        champ_id = request.key.champ_id,
                                        entry_id = ?request.key.entry_id,
                                        mods_fingerprint = request.key.mods,
                                        classic_slot = ?request.key.classic_slot,
                                        debounce_ms = request.due.saturating_duration_since(tokio::time::Instant::now()).as_millis(),
                                        reconnect = reconnecting,
                                        "Overlay build scheduled for the chosen skin"
                                    );
                                    pending_arm = Some(request);
                                }
                            }
                        }
                    } else if state.phase.is_between_matches()
                        && (flags.any_active()
                            || armed.is_some()
                            || arming.is_some()
                            || active_overlay.is_some()
                            || pending_arm.is_some())
                    {
                        info!(
                            phase = ?state.phase,
                            injected_session = flags.injected,
                            armed = armed.is_some(),
                            building = arming.is_some(),
                            pending = pending_arm.is_some(),
                            running = active_overlay.is_some(),
                            "Injection session reset for the next match"
                        );
                        live_restore.cancel();
                        session::end_match(&mut current_match, state.phase, active_overlay.is_some());
                        if flags.injected || active_overlay.is_some() {
                            leftover_games.record_running();
                        }
                        flags.reset();
                        pending_arm = None;
                        if let Some(abandoned) = arming.take() {
                            info!(
                                entry_id = ?abandoned.key.entry_id,
                                phase = ?state.phase,
                                "Champ select ended before the patcher was built; abandoning the build"
                            );
                        }
                        self.cleanups.start(active_overlay.take(), armed.take(), "session_reset");
                        set_injection_status(&self.state_tx, InjectionStatus::Idle);
                    }
                    let busy = flags.injected || armed.is_some() || arming.is_some();
                    let busy = busy || pending_arm.is_some() || active_overlay.is_some() || self.cleanups.pending();
                    let pending = pending_arm.as_ref().map(ArmRequest::key);
                    self.update_warm(&mut ahead, &state, busy, pending);
                }
            }
        }

        live_restore.cancel();
        ahead.stop(None).await;
        helpers.shutdown().await;
        drop(arming);
        self.cleanups.idle().await;
        session::stop_patchers(active_overlay.take(), armed.take(), "supervisor_stopped").await;

        info!("Injection supervisor task terminated cleanly");
    }
}
