use tracing::{debug, error, info, warn};

pub fn log_profile_resolution() {
    match bullet_platform::user_profile::resolution() {
        bullet_platform::user_profile::Resolution::SameUser { path } => {
            debug!(local_app_data = %path.display(), "Running as the desktop user");
        }
        bullet_platform::user_profile::Resolution::DesktopUser { path, own } => info!(
            local_app_data = %path.display(),
            own_profile = ?own,
            "Running as another account than the desktop user; data goes to the desktop user's profile"
        ),
        bullet_platform::user_profile::Resolution::OwnProfile { path, reason } => warn!(
            local_app_data = %path.display(),
            reason = %reason,
            "Desktop user could not be determined; using this process's own profile"
        ),
        bullet_platform::user_profile::Resolution::Unresolved { reason } => {
            error!(reason = %reason, "No LocalAppData could be resolved");
        }
    }
}

pub fn log_settings() {
    use bullet_platform::preferences::{
        AUTO_ACCEPT, FULL_LOADING, IN_CLIENT_UI, INJECTION, LIGHT_LOADING, NOTIFICATIONS,
        RANDOM_SKIN, load_reduce_motion,
    };
    info!(
        injection = INJECTION.load(),
        random_skin = RANDOM_SKIN.load(),
        light_loading = LIGHT_LOADING.load(),
        full_loading = FULL_LOADING.load(),
        in_client_ui = IN_CLIENT_UI.load(),
        reduce_motion = load_reduce_motion(),
        notifications = NOTIFICATIONS.load(),
        auto_accept = AUTO_ACCEPT.load(),
        "Settings loaded"
    );
}

pub fn report_dir_fallback<E: std::fmt::Display>(
    what: &str,
    resolved: &Result<std::path::PathBuf, E>,
    used: &std::path::Path,
) {
    if let Err(e) = resolved {
        warn!(
            folder = what,
            error = %e,
            fallback = %used.display(),
            "Folder could not be resolved; using a temporary one"
        );
    }
}

pub fn report_game_build(
    state_dir: &std::path::Path,
    game_dir: &std::path::Path,
    overlay_dir: &std::path::Path,
) {
    use bullet_platform::game_version::{self, BuildCheck};

    if game_dir.as_os_str().is_empty() {
        debug!("Game build not checked: the game folder is not known yet");
        return;
    }
    match game_version::check(state_dir, game_dir) {
        Ok(BuildCheck::Unchanged { stamp }) => {
            debug!(
                time_date_stamp = stamp,
                "Game build unchanged since the last run"
            );
        }
        Ok(BuildCheck::Changed { old, new }) => {
            info!(
                old,
                new, "Game build changed; invalidating overlay cache and locale (G2, G6)"
            );

            bullet_inject::overlay_cache::OverlayCache::invalidate(overlay_dir);
            bullet_app::catalog::invalidate_locale_cache();
        }
        Ok(BuildCheck::FirstSeen { new }) => {
            info!(new, "Game build recorded for the first time");
        }
        Err(e) => {
            warn!(
                game = %game_version::game_exe(game_dir).display(),
                error = %e,
                "Could not read or record the game build"
            );
        }
    }
}

pub fn report_injector_files(files: &[&std::path::Path]) {
    for file in files {
        let bytes = match std::fs::read(file) {
            Ok(bytes) => bytes,
            Err(e) => {
                warn!(file = %file.display(), error = %e, "Injector file could not be read for the report");
                continue;
            }
        };
        let modified_unix = std::fs::metadata(file)
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|age| age.as_secs());
        info!(
            file = %file.display(),
            bytes = bytes.len(),
            modified_unix = ?modified_unix,
            sha256 = %bullet_inject::dll_validator::compute_sha256(&bytes),
            "Injector file found"
        );
    }
}

pub fn remove_retired_files(state_dir: &std::path::Path) {
    for name in ["bridge.port", "bridge.token", "suspend.lock"] {
        let path = state_dir.join(name);
        match std::fs::remove_file(&path) {
            Ok(()) => info!(file = %path.display(), "Removed a file of a retired feature"),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => warn!(
                file = %path.display(),
                error = %e,
                "Could not remove a file of a retired feature"
            ),
        }
    }
}

pub fn ensure_user_data_dirs(state_dir: &std::path::Path, logs_dir: &std::path::Path) {
    let mut dirs = vec![state_dir.to_path_buf(), logs_dir.to_path_buf()];
    if let Ok(data_dir) = bullet_platform::paths::data_dir() {
        dirs.push(data_dir.join("library"));
        dirs.push(data_dir.join("custom_mods"));
    }
    for dir in dirs {
        if let Err(e) = std::fs::create_dir_all(&dir) {
            warn!(dir = %dir.display(), error = %e, "Could not create per-user data folder");
        }
    }
    seed_party_config(state_dir);
}

fn seed_party_config(state_dir: &std::path::Path) {
    let target = state_dir.join("party.json");
    if target.exists() {
        return;
    }
    let Some(exe_dir) = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(std::path::Path::to_path_buf))
    else {
        return;
    };
    let template = exe_dir.join("party.json");
    if !template.is_file() {
        return;
    }
    if let Err(e) = std::fs::copy(&template, &target) {
        warn!(
            from = %template.display(),
            to = %target.display(),
            error = %e,
            "Could not seed per-user party.json from install folder"
        );
    }
}

pub fn report_active_injector_files(paths: &crate::trigger::ResolvedPaths) {
    report_injector_files(&[&paths.native_host_exe, &paths.native_dll_path]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ensure_user_data_dirs_creates_state_and_logs_on_first_start() {
        let base = std::env::temp_dir().join(format!("bullet_s13_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base); // ignore-ok: test setup cleanup
        let state = base.join("state");
        let logs = base.join("logs");
        ensure_user_data_dirs(&state, &logs);
        assert!(state.is_dir());
        assert!(logs.is_dir());
        let _ = std::fs::remove_dir_all(&base); // ignore-ok: test teardown cleanup
    }
}
