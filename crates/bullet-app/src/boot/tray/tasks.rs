use tracing::{debug, info, warn};

pub fn tray_status(
    state: &bullet_core::state::AppState,
    tools_missing: bool,
    text: &'static bullet_platform::i18n::Text,
) -> &'static str {
    use bullet_core::phase::GamePhase;
    use bullet_core::state::InjectionStatus;

    if tools_missing {
        return text.status_tools_missing;
    }
    if !state.lcu_connected {
        return text.status_waiting_league;
    }
    match state.phase {
        GamePhase::Lobby => text.status_lobby,
        GamePhase::Matchmaking | GamePhase::CheckedIntoTournament => text.status_matchmaking,
        GamePhase::ReadyCheck => text.status_ready_check,
        GamePhase::ChampSelect => text.status_champ_select,
        GamePhase::Finalization => text.status_finalization,

        GamePhase::GameStart | GamePhase::InProgress => match state.injection {
            InjectionStatus::Pending => text.status_injecting,
            InjectionStatus::Confirmed => text.status_in_game_confirmed,
            InjectionStatus::Unconfirmed => text.status_in_game_unconfirmed,
            InjectionStatus::PatcherExited { code }
                if bullet_inject::pipeline::closed_by_another_program(code) =>
            {
                text.status_in_game_patcher_killed
            }
            InjectionStatus::Failed { .. } | InjectionStatus::PatcherExited { .. } => {
                text.status_in_game_failed
            }
            InjectionStatus::Idle => text.status_in_game,
        },
        GamePhase::Reconnect => text.status_reconnecting,
        GamePhase::None
        | GamePhase::WaitingForStats
        | GamePhase::PreEndOfGame
        | GamePhase::EndOfGame
        | GamePhase::FailedToLaunch
        | GamePhase::TerminatedInError => text.status_connected,
    }
}

pub fn spawn_custom_mods_notice(
    supervisor: &mut bullet_core::supervisor::Supervisor,
    notice_tray: bullet_platform::tray::TrayController,
    custom_mods_rx: tokio::sync::oneshot::Receiver<bullet_app::mod_repair::ScanSummary>,
) {
    supervisor.spawn_oneshot("custom-mods-notice", move |child_token| async move {
        let received = tokio::select! {
            _ = child_token.cancelled() => return,
            received = custom_mods_rx => received,
        };
        let Ok(summary) = received else {
            debug!("The custom mods scan ended without a report");
            return;
        };
        let text = bullet_platform::i18n::text();
        let mut lines = Vec::new();
        if summary.repaired > 0 {
            lines.push(bullet_platform::i18n::fill(
                text.custom_mods_repaired_body,
                "n",
                &summary.repaired.to_string(),
            ));
        }
        if summary.refused > 0 {
            lines.push(bullet_platform::i18n::fill(
                text.custom_mods_refused_body,
                "n",
                &summary.refused.to_string(),
            ));
        }
        if !lines.is_empty() {
            notice_tray.notify(text.custom_mods_repaired_title, &lines.join(" "));
        }
    });
}

pub fn spawn_update_check(
    supervisor: &mut bullet_core::supervisor::Supervisor,
    offer: crate::boot::update::UpdateOffer,
    update_notice: &bullet_app::update_check::UpdateNotice,
) {
    let state_rx_update = offer.state_rx.clone();
    let check = bullet_app::update_check::UpdateCheck {
        state_dir: offer.state_dir.clone(),
        notice: update_notice.clone(),
        notify: Box::new(move |latest| Box::pin(crate::boot::update::offer(offer.clone(), latest))),
    };
    supervisor.spawn("update-check", move |child_token| {
        bullet_app::update_check::run(check, state_rx_update, child_token)
    });
}

pub fn spawn_ltk_update_check(
    supervisor: &mut bullet_core::supervisor::Supervisor,
    offer: crate::boot::update::UpdateOffer,
    ltk_notice: &bullet_app::ltk_update::LtkUpdateNotice,
) {
    if !bullet_inject::provider::LTK_ENABLED {
        return;
    }
    let state_rx_ltk = offer.state_rx.clone();
    let check = bullet_app::ltk_update::LtkUpdateCheck {
        state_dir: offer.state_dir.clone(),
        notice: ltk_notice.clone(),
        notify: Box::new(move |installed, latest| {
            Box::pin(crate::boot::update::offer_ltk(
                offer.clone(),
                installed,
                latest,
            ))
        }),
    };
    supervisor.spawn("ltk-update-check", move |child_token| {
        bullet_app::ltk_update::run(check, state_rx_ltk, child_token)
    });
}

fn low_space_to_tell(missing_mb: Option<u64>, told: &mut bool) -> Option<u64> {
    let first = !std::mem::replace(told, missing_mb.is_some());
    missing_mb.filter(|_| first).map(|mb| mb.div_ceil(1024))
}

fn tell_low_space(
    tray: &bullet_platform::tray::TrayController,
    text: &'static bullet_platform::i18n::Text,
    told: &mut bool,
) {
    let missing = bullet_inject::wadalign::staging::missing_space_mb();
    if let Some(gb) = low_space_to_tell(missing, told) {
        let body = bullet_platform::i18n::fill(text.disk_full_body, "n", &gb.to_string());
        tray.notify(text.full_loading_planning, &body);
    }
}

pub fn spawn_tray_status(
    supervisor: &mut bullet_core::supervisor::Supervisor,
    state_rx: &bullet_core::state::StateReceiver,
    tray_controller: bullet_platform::tray::TrayController,
    tool_files: Vec<std::path::PathBuf>,
) {
    let mut state_rx_tray = state_rx.clone();
    let text = bullet_platform::i18n::text();
    bullet_app::full_load::attach_tray(tray_controller.clone());
    supervisor.spawn_essential("tray-status-updater", move |child_token| async move {
        let mut told_low_space = false;
        loop {
            tokio::select! {
                _ = child_token.cancelled() => break,
                res = state_rx_tray.changed() => {
                    if res.is_err() {
                        break;
                    }

                    tell_low_space(&tray_controller, text, &mut told_low_space);
                    let tools_missing = !tool_files.iter().all(|file| file.is_file());
                    let state = state_rx_tray.borrow();
                    tray_controller.update_status(tray_status(&state, tools_missing, text));
                    let (party_line, in_room) = bullet_app::control_panel::party_line(&state.shown_party_status(), state.party_hosting, text);
                    tray_controller.update_party(&party_line, in_room);
                }
            }
        }
    });
}

pub fn spawn_activation_listener(
    supervisor: &mut bullet_core::supervisor::Supervisor,
    activation_panel: Option<bullet_platform::panel::PanelLinks>,
) {
    match bullet_platform::activation::ActivationListener::create(crate::INSTANCE_NAME) {
        Ok(listener) => {
            supervisor.spawn_essential("activation-listener", move |child_token| async move {
                loop {
                    tokio::select! {
                        _ = child_token.cancelled() => break,
                        () = tokio::time::sleep(tokio::time::Duration::from_millis(400)) => {
                            if listener.take_request() {
                                info!("Another launch was detected; surfacing this instance");
                                match &activation_panel {
                                    Some(links) => bullet_platform::panel::show_panel(links.clone()),
                                    None => bullet_platform::welcome::show_welcome_window(),
                                }
                            }
                        }
                    }
                }
                drop(listener);
            });
        }

        Err(e) => {
            warn!(error = %e, "Could not create the activation listener");
        }
    }
}

pub fn spawn_log_drop_monitor(
    supervisor: &mut bullet_core::supervisor::Supervisor,
    dropped_lines: tracing_appender::non_blocking::ErrorCounter,
) {
    supervisor.spawn_essential("log-drop-monitor", move |child_token| async move {
        let mut reported = 0usize;
        loop {
            tokio::select! {
                _ = child_token.cancelled() => break,
                () = tokio::time::sleep(std::time::Duration::from_secs(30)) => {
                    let now = dropped_lines.dropped_lines();
                    if now > reported {
                        warn!(
                            dropped_lines = now,
                            since_last_report = now - reported,
                            "Log writer queue overflowed; lines were dropped"
                        );
                        reported = now;
                    }
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::low_space_to_tell;

    #[test]
    fn low_space_is_told_once_and_again_only_after_it_came_back() {
        let mut told = false;
        assert_eq!(low_space_to_tell(None, &mut told), None);
        assert_eq!(low_space_to_tell(Some(1025), &mut told), Some(2));
        assert_eq!(low_space_to_tell(Some(900), &mut told), None);
        assert_eq!(low_space_to_tell(None, &mut told), None);
        assert_eq!(low_space_to_tell(Some(1), &mut told), Some(1));
    }
}
