use std::time::{Duration, Instant};

use tokio_util::sync::CancellationToken;
use tracing::{debug, info, warn};

use bullet_app::catalog;

use crate::trigger;

const CLIENT_OPENING: Duration = Duration::from_secs(120);

#[derive(Default)]
struct ClientOpening {
    seen_since: Option<Instant>,
}

impl ClientOpening {
    fn holds(&mut self, client_running: bool, now: Instant) -> bool {
        if !client_running {
            self.seen_since = None;
            return false;
        }
        let since = *self.seen_since.get_or_insert(now);
        now.duration_since(since) < CLIENT_OPENING
    }
}

fn client_running() -> bool {
    bullet_platform::process::ProcessFinder::find_any_process(&["LeagueClient.exe"])
        .unwrap_or_else(|e| {
            debug!(error = %e, "Process list unavailable; the prewarm does not wait for the client to open");
            None
        })
        .is_some()
}

pub fn resolve_library(paths: &mut trigger::ResolvedPaths) -> (std::path::PathBuf, bool) {
    paths.library_dir = catalog::resolve_library_root(&paths.library_dir);
    let mut library_root = paths.library_dir.clone();
    if let Err(e) = std::fs::create_dir_all(&library_root) {
        warn!(path = %library_root.display(), error = %e, "Could not create library root directory");
    }

    let local_library = bullet_platform::paths::data_dir()
        .map(|d| d.join("library"))
        .unwrap_or_else(|_| library_root.clone());

    let dir_has_content = |dir: &std::path::Path| -> bool {
        dir.is_dir()
            && std::fs::read_dir(dir)
                .map(|mut entries| entries.any(|e| e.is_ok()))
                .unwrap_or(false)
    };

    let mut library_has_content = dir_has_content(&library_root);
    if !library_has_content || (!dir_has_content(&local_library) && library_root != local_library) {
        let fallback_candidates = [
            paths.tools_dir.parent().map(|p| p.join("library")),
            std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(|p| p.join("library"))),
            if library_has_content {
                Some(library_root.clone())
            } else {
                None
            },
        ];
        if let Some(source) = fallback_candidates
            .into_iter()
            .flatten()
            .find(|p| dir_has_content(p))
        {
            if source != local_library {
                info!(
                    source = %source.display(),
                    target = %local_library.display(),
                    "Seeding skin library into LocalAppData"
                );
                seed_directory(&source, &local_library);
            }
            if dir_has_content(&local_library) {
                paths.library_dir = local_library.clone();
                library_root = local_library;
                library_has_content = true;
            } else {
                warn!(
                    fallback = %source.display(),
                    "Could not seed LocalAppData library; falling back to read-only library source"
                );
                paths.library_dir = source.clone();
                library_root = source;
                library_has_content = true;
            }
        }
    }
    (library_root, library_has_content)
}

pub fn spawn_prewarm(
    supervisor: &mut bullet_core::supervisor::Supervisor,
    paths: &trigger::ResolvedPaths,
    state_dir_path: &std::path::Path,
    state_rx: &bullet_core::state::StateReceiver,
    shutdown_token: &CancellationToken,
    custom_mods_notice: &bullet_app::mod_repair::CustomModsNotice,
    custom_mods_tx: tokio::sync::oneshot::Sender<bullet_app::mod_repair::ScanSummary>,
) {
    bullet_inject::wadalign::kept::keep_plans_in(&state_dir_path.join("wad_plans_v1"));
    if paths.game_dir.is_dir() {
        bullet_inject::overlay_builder::persist_game_index_in(state_dir_path);
        bullet_wad::align::set_large_chunk_cache_dir(state_dir_path);
        let scan_notice = custom_mods_notice.clone();
        let gate_state = state_rx.clone();
        let gate_token = shutdown_token.clone();
        let game_dir = paths.game_dir.clone();
        let cache_dir = state_dir_path.to_path_buf();
        let generated_dir = paths.mods_dir.clone();
        let mod_roots: Vec<std::path::PathBuf> = paths
            .mod_roots
            .iter()
            .map(|root| root.path.clone())
            .collect();
        let import_checks = bullet_app::mod_repair::ImportChecks {
            roots: mod_roots.clone(),
            game_dir: game_dir.clone(),
            state_dir: cache_dir.clone(),
            notice: scan_notice.clone(),
            state: state_rx.clone(),
        };
        supervisor.spawn("custom-mod-imports", move |token| import_checks.run(token));
        let spawned = std::thread::Builder::new()
            .name("bullet-prewarm".into())
            .spawn(move || {
                let _background = bullet_platform::process::BackgroundThread::enter();
                let busy = || {
                    let phase = gate_state.borrow().phase;
                    bullet_app::full_load::is_closed()
                        || bullet_app::update_check::is_busy(phase)
                        || matches!(
                            phase,
                            bullet_core::phase::GamePhase::Lobby
                                | bullet_core::phase::GamePhase::Matchmaking
                        )
                };
                let mut step = std::time::Instant::now();
                let mut waiting_logged = false;
                while !gate_token.is_cancelled() && busy() {
                    if !waiting_logged {
                        debug!("Background prewarm waiting until the client is idle");
                        waiting_logged = true;
                    }
                    std::thread::sleep(std::time::Duration::from_secs(2));
                }
                let waited_ms = step.elapsed().as_millis();
                step = std::time::Instant::now();
                if !gate_token.is_cancelled() && !busy() {
                    bullet_inject::wadalign::prewarm_static_caches(&game_dir);
                }
                let static_caches_ms = step.elapsed().as_millis();
                step = std::time::Instant::now();
                bullet_classic::generator::remove_stale_generated(
                    &game_dir,
                    &generated_dir,
                    || gate_token.is_cancelled() || busy(),
                );
                let stale_cleanup_ms = step.elapsed().as_millis();
                step = std::time::Instant::now();
                let report = bullet_app::mod_repair::repair_custom_mods(
                    &mod_roots,
                    &game_dir,
                    &cache_dir,
                    &|| gate_token.is_cancelled() || busy(),
                );
                if !report.repaired.is_empty() {
                    bullet_app::control_panel::bump_repair_epoch();
                }
                if let Some(totals) = report.totals {
                    scan_notice.set(totals);
                }
                let _ = custom_mods_tx.send(report.this_run()); // ignore-ok: without a tray nobody listens, and the panel still reads the totals
                let mod_repair_ms = step.elapsed().as_millis();
                step = std::time::Instant::now();
                let opening = std::cell::RefCell::new(ClientOpening::default());
                bullet_classic::generator::prewarm_companions(&game_dir, &cache_dir, || {
                    let client_opening =
                        opening.borrow_mut().holds(client_running(), Instant::now());
                    if gate_token.is_cancelled() {
                        bullet_classic::generator::PrewarmGate::Stop
                    } else if busy() || client_opening {
                        bullet_classic::generator::PrewarmGate::Wait
                    } else {
                        bullet_classic::generator::PrewarmGate::Go
                    }
                });
                info!(
                    waited_ms,
                    static_caches_ms,
                    stale_cleanup_ms,
                    mod_repair_ms,
                    companions_ms = step.elapsed().as_millis(),
                    cancelled = gate_token.is_cancelled(),
                    "Background prewarm finished"
                );
            });
        if let Err(e) = spawned {
            warn!(error = %e, "Prewarm not started; the game is indexed and each champion scanned when needed");
        }
    } else {
        warn!(
            game = %paths.game_dir.display(),
            "The game folder is not known; the chunk cache and the game index stay off this session"
        );
        drop(custom_mods_tx);
    }
}

pub fn spawn_storage_profile(
    supervisor: &mut bullet_core::supervisor::Supervisor,
    game_dir: &std::path::Path,
    state_dir_path: &std::path::Path,
) {
    let game_dir = Some(game_dir.to_path_buf()).filter(|dir| !dir.as_os_str().is_empty());
    let data_dir =
        bullet_platform::paths::data_dir().unwrap_or_else(|_| state_dir_path.to_path_buf());
    supervisor.spawn("storage-profile", move |child_token| async move {
        let profiled = tokio::task::spawn_blocking(move || {
            bullet_app::host::log_storage_profile(game_dir.as_deref(), &data_dir);
        })
        .await;
        if let Err(e) = profiled {
            warn!(error = %e, "Storage profile not logged");
        }
        child_token.cancelled().await;
    });
}

pub fn spawn_skin_sync(
    supervisor: &mut bullet_core::supervisor::Supervisor,
    library_root: &std::path::Path,
) {
    let env_value = std::env::var(bullet_core::env::SKIN_SYNC).ok();
    let sync_config = bullet_app::skin_sync::SkinSyncConfig::from_env_value(env_value.as_deref());
    if sync_config.is_none() && env_value.is_some() {
        warn!(
            variable = bullet_core::env::SKIN_SYNC,
            "The skin sync setting was rejected; the skin library is not downloaded"
        );
    }
    if let Some(sync_config) = sync_config {
        info!(
            library = %library_root.display(),
            source = %sync_config.zip_url,
            "Skin library download enabled (BULLET_SKIN_SYNC)"
        );
        let sync_lib_dir = library_root.to_path_buf();
        supervisor.spawn("skin-sync", move |child_token| async move {
            bullet_app::full_load::wait_open(&child_token).await;
            tokio::select! {
                _ = child_token.cancelled() => {}
                res = bullet_app::skin_sync::sync_skin_library(
                    &sync_lib_dir,
                    &sync_config,
                    false,
                ) => {
                    match res {
                        Ok(bullet_app::skin_sync::SkinSyncResult::Updated { sha, files_extracted }) => {
                            info!(
                                sha = %sha,
                                files = files_extracted,
                                "Skin library synchronized and updated from upstream repository"
                            );
                        }
                        Ok(bullet_app::skin_sync::SkinSyncResult::UpToDate { sha }) => {
                            debug!(sha = %sha, "Skin library is up to date with upstream repository");
                        }
                        Ok(bullet_app::skin_sync::SkinSyncResult::Skipped { reason }) => {
                            debug!(reason = %reason, "Skin library synchronization skipped");
                        }
                        Err(e) => {
                            warn!(error = %e, "Skin library sync failed; existing skins remain functional");
                        }
                    }
                }
            }
        });
    }
}

pub fn seed_directory(src: &std::path::Path, dst: &std::path::Path) {
    if !src.exists() {
        return;
    }
    let mut failures = SeedFailures::default();
    seed_into(src, dst, &mut failures);
    if let Some(first) = failures.first {
        warn!(
            src = %src.display(),
            dst = %dst.display(),
            failed = failures.count,
            first_error = first,
            "Some seeded library files could not be created"
        );
    }
}

#[derive(Default)]
struct SeedFailures {
    count: usize,
    first: Option<String>,
}

impl SeedFailures {
    fn record(&mut self, path: &std::path::Path, error: &std::io::Error) {
        self.count += 1;
        self.first
            .get_or_insert_with(|| format!("{}: {error}", path.display()));
    }
}

fn seed_into(src: &std::path::Path, dst: &std::path::Path, failures: &mut SeedFailures) {
    if let Err(e) = std::fs::create_dir_all(dst) {
        failures.record(dst, &e);
        return;
    }
    let entries = match std::fs::read_dir(src) {
        Ok(entries) => entries,
        Err(e) => {
            failures.record(src, &e);
            return;
        }
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let target = dst.join(entry.file_name());
        if path.is_dir() {
            seed_into(&path, &target, failures);
        } else if path.is_file() && !target.exists() && std::fs::hard_link(&path, &target).is_err()
        {
            if let Err(e) = std::fs::copy(&path, &target) {
                failures.record(&target, &e);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_prewarm_leaves_the_disk_to_a_client_that_is_opening() {
        let start = Instant::now();
        let mut opening = ClientOpening::default();
        assert!(!opening.holds(false, start));
        assert!(opening.holds(true, start));
        assert!(opening.holds(true, start + CLIENT_OPENING - Duration::from_secs(1)));
        assert!(!opening.holds(true, start + CLIENT_OPENING));
    }

    #[test]
    fn a_client_opened_again_is_waited_for_again() {
        let start = Instant::now();
        let mut opening = ClientOpening::default();
        assert!(opening.holds(true, start));
        let settled = start + CLIENT_OPENING;
        assert!(!opening.holds(true, settled));
        assert!(!opening.holds(false, settled));
        assert!(opening.holds(true, settled + Duration::from_secs(1)));
    }
}
