use tokio_util::sync::CancellationToken;
use tracing::{debug, info, warn};

pub struct ReleaseNotices {
    pub bullet: bullet_app::update_check::UpdateNotice,
    pub ltk: bullet_app::ltk_update::LtkUpdateNotice,
    pub custom_mods: bullet_app::mod_repair::CustomModsNotice,
    pub repair: bullet_app::control_panel::RepairState,
}

pub fn panel_links_for(
    tray: &bullet_platform::tray::TrayController,
    state_rx: bullet_core::state::StateReceiver,
    tools: Vec<std::path::PathBuf>,
    game_dir: std::path::PathBuf,
    elevated: bool,
    notices: ReleaseNotices,
) -> bullet_platform::panel::PanelLinks {
    let controller = tray.clone();
    let last_failing = std::sync::Mutex::new(Vec::<String>::new());
    let snapshot = move || {
        let (party_line, in_room) = controller.party();
        let (lcu_connected, party_members) = {
            let st = state_rx.borrow();
            let mut members = Vec::new();
            if in_room && st.party_share {
                if let Some(me) = st
                    .local_summoner_name
                    .as_deref()
                    .map(str::trim)
                    .filter(|n| !n.is_empty())
                {
                    members.push(me.to_owned());
                }
                for peer in &st.party_peers {
                    let name = peer.display_name.trim();
                    if !name.is_empty() {
                        members.push(name.to_owned());
                    } else {
                        members.push(format!("Player #{}", peer.member_id % 1000));
                    }
                }
            }
            (st.lcu_connected, members)
        };
        let autostart = match bullet_platform::autostart::is_enabled() {
            Ok(enabled) => enabled,
            Err(e) => {
                debug!(error = %e, "Start with Windows setting unreadable; shown as off");
                false
            }
        };
        let facts = bullet_app::control_panel::Facts {
            status: controller.status(),
            party_line,
            in_room,
            party_members,
            auto_accept: bullet_platform::preferences::AUTO_ACCEPT.is_enabled(),
            injection: bullet_platform::preferences::INJECTION.is_enabled(),
            random_skin: bullet_platform::preferences::RANDOM_SKIN.is_enabled(),
            light_loading: bullet_platform::preferences::LIGHT_LOADING.is_enabled(),
            full_loading: bullet_platform::preferences::FULL_LOADING.is_enabled(),
            full_loading_ssd: bullet_app::full_load::game_on_ssd(&game_dir),
            in_client_ui: bullet_platform::preferences::IN_CLIENT_UI.is_enabled(),
            autostart,
            reduce_motion: bullet_platform::preferences::REDUCE_MOTION.is_enabled(),
            notifications: bullet_platform::preferences::NOTIFICATIONS.is_enabled(),
            tools_present: bullet_app::control_panel::tools_present(&tools)
                || bullet_app::control_panel::game_found(&game_dir),
            game_found: bullet_app::control_panel::game_found(&game_dir),
            lcu_connected,
            elevated,
            league_elevated: bullet_app::control_panel::league_process_elevated().is_some(),
            update: notices.bullet.available().map(|latest| latest.to_string()),
            ltk_update: notices.ltk.available(),
            custom_mods: notices.custom_mods.summary(),
            stats: bullet_platform::paths::state_dir()
                .ok()
                .map(|dir| bullet_app::stats::load_summary(&dir))
                .unwrap_or_default(),
            repair: notices.repair.snapshot(),
        };
        let snapshot = bullet_app::control_panel::snapshot(&facts, bullet_platform::i18n::text());
        let failing = snapshot.checks.iter().filter(|check| !check.ok);
        let labels: Vec<String> = failing.clone().map(|check| check.label.clone()).collect();
        let mut last = last_failing
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if *last != labels {
            if labels.is_empty() {
                info!(recovered = ?*last, "Control panel checks recovered; all pass");
            } else {
                let details: Vec<String> = failing
                    .map(|check| format!("{}: {}", check.label, check.detail))
                    .collect();
                warn!(failing = ?details, "Control panel shows failing checks");
            }
            *last = labels;
        }
        snapshot
    };
    bullet_platform::panel::PanelLinks {
        events: tray.events(),
        snapshot: std::sync::Arc::new(snapshot),
    }
}

pub struct TrayActions {
    pub shutdown: CancellationToken,
    pub logs_dir: Option<std::path::PathBuf>,
    pub tools_dir: std::path::PathBuf,
    pub mods_dir: std::path::PathBuf,
    pub mod_roots: Vec<std::path::PathBuf>,
    pub state_dir: std::path::PathBuf,
    pub notifier: bullet_platform::tray::TrayController,
    pub party_tx: tokio::sync::mpsc::UnboundedSender<bullet_app::party_manager::PartyCommand>,
    pub links: bullet_platform::panel::PanelLinks,
    pub mark_state: bullet_core::state::StateReceiver,
    pub mark_live: bullet_app::live_game::LiveGame,
    pub custom_mods: bullet_app::mod_repair::CustomModsNotice,
    pub repair: bullet_app::control_panel::RepairState,
}

impl TrayActions {
    pub fn handle(&self, event: bullet_platform::tray::TrayEvent) {
        match event {
            bullet_platform::tray::TrayEvent::Quit => {
                info!("Shutdown requested via system tray");
                self.shutdown.cancel();
            }
            bullet_platform::tray::TrayEvent::PartyCreate => {
                // ignore-ok: the manager is gone only when the app is shutting down
                let _ = self
                    .party_tx
                    .send(bullet_app::party_manager::PartyCommand::Create);
            }
            bullet_platform::tray::TrayEvent::PartyJoin => {
                // ignore-ok: the manager is gone only when the app is shutting down
                let _ = self
                    .party_tx
                    .send(bullet_app::party_manager::PartyCommand::Join);
            }
            bullet_platform::tray::TrayEvent::PartyLeave => {
                // ignore-ok: the manager is gone only when the app is shutting down
                let _ = self
                    .party_tx
                    .send(bullet_app::party_manager::PartyCommand::Leave);
            }
            bullet_platform::tray::TrayEvent::OpenMods => {
                let _ = std::fs::create_dir_all(&self.mods_dir); // ignore-ok: create dir if missing before opening
                if let Err(e) = bullet_platform::shell::open_folder(&self.mods_dir) {
                    warn!(error = %e, mods = %self.mods_dir.display(), "Could not open the custom mods folder");
                }
            }
            bullet_platform::tray::TrayEvent::RestoreMods => {
                let text = bullet_platform::i18n::text();
                let outcome =
                    bullet_app::mod_repair::restore_originals(&self.mod_roots, &self.state_dir);
                let ok = !outcome.busy && outcome.failed.is_empty();
                let body = if outcome.busy {
                    text.custom_mods_restore_busy.to_owned()
                } else if let Some(first) = outcome.failed.first() {
                    warn!(failed = ?outcome.failed, restored = outcome.restored, "Some custom mods could not be restored to their originals");
                    bullet_platform::i18n::fill(text.custom_mods_restore_failed, "error", first)
                } else {
                    bullet_platform::i18n::fill(
                        text.custom_mods_restored_body,
                        "n",
                        &outcome.restored.to_string(),
                    )
                };
                self.repair.set_feedback(ok, body.clone());
                bullet_platform::panel::refresh_open_panel();
                self.notifier.notify(text.custom_mods_restored_title, &body);
            }
            bullet_platform::tray::TrayEvent::Activated => {
                bullet_platform::panel::show_panel(self.links.clone());
            }
            bullet_platform::tray::TrayEvent::ToggleInjection => {
                match bullet_platform::preferences::INJECTION.toggle() {
                    Ok(enabled) => info!(enabled, "Skin injection changed from the control panel"),
                    Err(e) => warn!(error = %e, "Could not change the skin injection setting"),
                }
            }
            bullet_platform::tray::TrayEvent::ToggleRandomSkin => {
                match bullet_platform::preferences::RANDOM_SKIN.toggle() {
                    Ok(enabled) => info!(
                        enabled,
                        "Random skin when none is chosen changed from the control panel"
                    ),
                    Err(e) => warn!(error = %e, "Could not change the random skin setting"),
                }
            }
            bullet_platform::tray::TrayEvent::ToggleLightLoading
                if bullet_platform::preferences::FULL_LOADING.is_enabled() =>
            {
                info!("Light loading stays off while full loading is on");
            }
            bullet_platform::tray::TrayEvent::ToggleLightLoading => {
                match bullet_platform::preferences::LIGHT_LOADING.toggle() {
                    Ok(enabled) => info!(
                        enabled,
                        "Light match loading changed from the control panel"
                    ),
                    Err(e) => warn!(error = %e, "Could not change the light match loading setting"),
                }
            }
            bullet_platform::tray::TrayEvent::ToggleFullLoading => {
                match bullet_platform::preferences::FULL_LOADING.toggle() {
                    Ok(enabled) => {
                        info!(enabled, "Full loading changed from the control panel");
                        if enabled {
                            bullet_app::full_load::turned_on();
                            bullet_platform::panel::refresh_open_panel();
                        }
                    }
                    Err(e) => warn!(error = %e, "Could not change the full loading setting"),
                }
            }
            bullet_platform::tray::TrayEvent::ToggleInClientUi => {
                match bullet_platform::preferences::IN_CLIENT_UI.toggle() {
                    Ok(enabled) => {
                        info!(
                            enabled,
                            "In-client skin selection changed from the control panel"
                        );
                        if !enabled {
                            let tools = vec![self.tools_dir.clone()];
                            drop(tokio::spawn(async move {
                                bullet_inject::ltf::deactivate_in_client_ui(&tools).await;
                            }));
                        }
                    }
                    Err(e) => {
                        warn!(error = %e, "Could not change the in-client skin selection setting")
                    }
                }
            }
            bullet_platform::tray::TrayEvent::OpenLogs => {
                match self.logs_dir {
                    Some(ref dir) => {
                        let _ = std::fs::create_dir_all(dir); // ignore-ok: open_folder below refuses a missing folder and that refusal is logged
                        if let Err(e) = bullet_platform::shell::open_folder(dir) {
                            warn!(error = %e, "Could not open the logs folder");
                        }
                    }
                    None => warn!(
                        "Logs folder requested from the tray, but its path could not be resolved at boot"
                    ),
                }
            }
            bullet_platform::tray::TrayEvent::OpenTools => {
                let _ = std::fs::create_dir_all(&self.tools_dir); // ignore-ok: create dir if missing before opening
                if let Err(e) = bullet_platform::shell::open_folder(&self.tools_dir) {
                    warn!(error = %e, tools = %self.tools_dir.display(), "Could not open the tools folder");
                }
            }
            bullet_platform::tray::TrayEvent::About => {
                bullet_platform::welcome::show_about_window();
            }
            bullet_platform::tray::TrayEvent::MarkProblem => {
                super::repair::handle_mark_problem(&self.mark_state, &self.mark_live, &self.repair);
            }
            bullet_platform::tray::TrayEvent::ExportDiagnostics => {
                super::repair::handle_export_diagnostics(self.logs_dir.as_deref(), &self.repair);
            }
            bullet_platform::tray::TrayEvent::RepairSkins => {
                super::repair::spawn_repair_skins(
                    self.repair.clone(),
                    self.custom_mods.clone(),
                    self.mod_roots.clone(),
                    self.state_dir.clone(),
                    self.notifier.clone(),
                );
            }
            bullet_platform::tray::TrayEvent::RepairClient => {
                super::repair::spawn_repair_client(
                    self.repair.clone(),
                    self.state_dir.clone(),
                    self.notifier.clone(),
                );
            }
            bullet_platform::tray::TrayEvent::PickLtkManager => {
                super::repair::spawn_pick_ltk_manager(
                    self.repair.clone(),
                    self.state_dir.clone(),
                    self.notifier.clone(),
                );
            }
            bullet_platform::tray::TrayEvent::ToggleReduceMotion => {
                match bullet_platform::preferences::REDUCE_MOTION.toggle() {
                    Ok(enabled) => info!(enabled, "Reduced motion changed from the control panel"),
                    Err(e) => warn!(error = %e, "Could not change the reduced motion setting"),
                }
            }
            bullet_platform::tray::TrayEvent::ToggleNotifications => {
                match bullet_platform::preferences::NOTIFICATIONS.toggle() {
                    Ok(enabled) => info!(enabled, "Notifications changed from the control panel"),
                    Err(e) => warn!(error = %e, "Could not change the notifications setting"),
                }
            }
            bullet_platform::tray::TrayEvent::ResetDefaults => {
                super::repair::handle_reset_defaults(&self.repair);
            }
            bullet_platform::tray::TrayEvent::ResetStats => {
                bullet_app::stats::reset_session();
                bullet_platform::panel::refresh_open_panel();
            }
            bullet_platform::tray::TrayEvent::OpenRelease => {
                let page = bullet_app::update_check::release_page();
                if let Err(e) = bullet_platform::shell::open_web_page(&page) {
                    warn!(error = %e, page = %page, "Could not open the release page");
                }
            }
            bullet_platform::tray::TrayEvent::OpenLtkRelease => {
                let page = bullet_app::ltk_update::LTK_RELEASES_PAGE;
                if let Err(e) = bullet_platform::shell::open_web_page(page) {
                    warn!(error = %e, page = %page, "Could not open the LTK Manager release page");
                }
            }
            bullet_platform::tray::TrayEvent::OpenProject => {
                let page = bullet_platform::star_gate::REPOSITORY_URL;
                if let Err(e) = bullet_platform::shell::open_web_page(page) {
                    warn!(error = %e, page = %page, "Could not open the GitHub repository page");
                }
            }
            bullet_platform::tray::TrayEvent::ToggleAutostart => {
                match bullet_platform::autostart::toggle() {
                    Ok(enabled) => info!(enabled, "Start with Windows changed from the tray"),
                    Err(e) => warn!(error = %e, "Could not change the Start with Windows setting"),
                }
            }
            bullet_platform::tray::TrayEvent::ToggleAutoAccept => {
                match bullet_platform::preferences::AUTO_ACCEPT.toggle() {
                    Ok(enabled) => info!(enabled, "Automatic match accept changed from the tray"),
                    Err(e) => {
                        warn!(error = %e, "Could not change the automatic match accept setting")
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tasks::tray_status;
    use bullet_core::phase::GamePhase;
    use bullet_core::state::{AppState, InjectionStatus};

    fn in_game(injection: InjectionStatus) -> AppState {
        AppState {
            lcu_connected: true,
            phase: GamePhase::InProgress,
            injection,
            ..AppState::default()
        }
    }

    #[test]
    fn a_patcher_closed_by_another_program_is_told_apart_from_a_failure() {
        let text = bullet_platform::i18n::text();
        assert_eq!(
            tray_status(
                &in_game(InjectionStatus::PatcherExited { code: 0x4001_0004 }),
                false,
                text
            ),
            text.status_in_game_patcher_killed
        );
        assert_eq!(
            tray_status(
                &in_game(InjectionStatus::PatcherExited { code: 1 }),
                false,
                text
            ),
            text.status_in_game_failed
        );
    }
}
