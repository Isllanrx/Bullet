use tracing::{debug, info, warn};

use crate::trigger;

#[cfg_attr(target_os = "macos", allow(unused_variables))]
pub fn injector_unusable(paths: &trigger::ResolvedPaths) -> bool {
    #[cfg(target_os = "macos")]
    {
        info!(
            bullet_version = %bullet_platform::version::display_version(),
            "Built-in macOS Mach-O engine ready"
        );
        return false;
    }
    #[cfg(not(target_os = "macos"))]
    {
        use bullet_app::startup::{InjectorRefusal, injector_refusal};
        use bullet_inject::provider::{ProviderKind, ProviderSelectionContext, ProviderSelector};

        let text = bullet_platform::i18n::text();
        let mut tools_dirs = bullet_platform::paths::tools_dir_candidates(&paths.overlay_dir);
        if !tools_dirs.contains(&paths.tools_dir) {
            tools_dirs.insert(0, paths.tools_dir.clone());
        }
        let selection = ProviderSelector::resolve(&ProviderSelectionContext::discover(
            tools_dirs,
            paths.game_dir.clone(),
        ));
        if let Some(chosen) = selection.chosen {
            info!(
                provider = chosen.name,
                kind = ?chosen.kind,
                host = ?chosen.host_exe,
                dll = ?chosen.dll_path,
                bullet_version = %bullet_platform::version::display_version(),
                "Injection provider accepted at startup"
            );
            if chosen.kind == ProviderKind::Ltf {
                warn_if_manager_outdated(text);
            }
            if chosen.kind == ProviderKind::OnDisk {
                if bullet_inject::ltf::sources::is_prepared() {
                    let restored = bullet_inject::ltf::sources::recover_pending();
                    warn!(
                        restored,
                        "Files left prepared by a previous session were put back"
                    );
                }
                let dirty = bullet_inject::wadalign::scan_unrestored(&paths.game_dir);
                if !dirty.is_empty() {
                    warn!(
                        files = dirty.len(),
                        "on-disk WAD patches from a previous session detected; restoring game WADs"
                    );
                    let started = std::time::Instant::now();
                    match bullet_inject::wadalign::restore_from_disk(&paths.game_dir) {
                        Ok(n) => info!(
                            restored = n,
                            elapsed_ms = started.elapsed().as_millis(),
                            "previous-session WAD patches restored at startup"
                        ),
                        Err(e) => {
                            warn!(error = %e, elapsed_ms = started.elapsed().as_millis(), "could not restore previous-session WAD patches; manual recovery may be needed")
                        }
                    }
                }
            }
            let _ = bullet_app::control_panel::de_elevate_riot_client(false); // ignore-ok: startup background Riot de-elevation count is informational
            return false;
        }

        let refusal = injector_refusal(&paths.native_host_exe, &paths.native_dll_path);
        if let Some(refusal) = &refusal {
            let tools_can_serve = bullet_inject::provider::LTK_ENABLED
                && std::env::current_exe()
                    .is_ok_and(|exe| bullet_app::self_update::is_installed_copy(&exe));
            let game_known = paths.game_dir.join("DATA").join("FINAL").is_dir();
            if bullet_app::startup::waits_for_game_folder(refusal, tools_can_serve, game_known) {
                warn!(
                    tools = %paths.tools_dir.display(),
                    diagnostics = %selection.summary(),
                    "No injection provider yet: the League folder is not known; Bullet starts and looks for the game again when a skin is prepared"
                );
                return false;
            }
        }
        let (title, body) = match refusal {
            None => {
                info!(
                    provider = "native",
                    host = %paths.native_host_exe.display(),
                    dll = %paths.native_dll_path.display(),
                    diagnostics = %selection.summary(),
                    bullet_version = %bullet_platform::version::display_version(),
                    "Injection provider accepted at startup"
                );
                warn_if_manager_outdated(text);
                let _ = bullet_app::control_panel::de_elevate_riot_client(false); // ignore-ok: startup background Riot de-elevation count is informational
                return false;
            }
            Some(InjectorRefusal::Missing) => {
                warn!(
                    tools = %paths.tools_dir.display(),
                    diagnostics = %selection.summary(),
                    "Bullet stopped at startup: no usable injection provider was found"
                );
                (text.missing_tools_title, text.missing_tools_body)
            }
            Some(InjectorRefusal::NotTrusted(files)) => {
                for (file, error) in &files {
                    warn!(
                        file = %file.display(),
                        error = %error,
                        "Bullet stopped at startup: a native engine file is not signed by Bullet's publisher"
                    );
                }
                (text.broken_tools_title, text.broken_tools_body)
            }
        };
        bullet_platform::shell::message_box_warning(title, body);
        true
    }
}

#[cfg_attr(target_os = "macos", allow(dead_code))]
fn warn_if_manager_outdated(text: &bullet_platform::i18n::Text) {
    use bullet_inject::ltf::{MIN_MANAGER_VERSION, ManagerInstallState, check_manager_install};
    use bullet_platform::i18n::fill;
    use bullet_platform::version::{display_version, format_version};

    if !bullet_inject::provider::LTK_ENABLED {
        return;
    }
    match check_manager_install() {
        ManagerInstallState::Ready { path, version } => {
            let ver = version.map_or_else(|| "unknown".into(), format_version);
            info!(
                manager = %path.display(),
                manager_version = %ver,
                bullet_version = %display_version(),
                "Mod Manager install verified"
            );
        }
        ManagerInstallState::Outdated { path, found } => {
            let found_str = format_version(found);
            let req_str = format_version(MIN_MANAGER_VERSION);
            let bullet_ver = display_version();
            warn!(
                manager = %path.display(),
                found = %found_str,
                required = %req_str,
                bullet = %bullet_ver,
                "Mod Manager is outdated"
            );
            let body = fill(
                &fill(
                    &fill(text.manager_outdated_body, "found", &found_str),
                    "bullet",
                    bullet_ver,
                ),
                "required",
                &req_str,
            );
            bullet_platform::shell::message_box_warning(text.manager_outdated_title, &body);
        }
        ManagerInstallState::Missing => {
            let desktop_roaming = bullet_platform::user_profile::local_app_data()
                .ok()
                .and_then(|p| p.parent().map(|a| a.join("Roaming")));
            let appdata_exists = desktop_roaming
                .into_iter()
                .chain(std::env::var("APPDATA").ok().map(std::path::PathBuf::from))
                .any(|dir| dir.join("dev.leaguetoolkit.manager").is_dir());
            let env_override = std::env::var("BULLET_LTK_MANAGER")
                .or_else(|_| std::env::var("LTK_MANAGER_EXE"))
                .ok();
            debug!(
                appdata_profile_exists = appdata_exists,
                env_override_set = env_override.is_some(),
                "Optional Mod Manager (ltk-manager.exe) was not found on this PC; continuing without it"
            );
        }
    }
}
