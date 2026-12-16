use std::collections::HashSet;
use std::path::PathBuf;
use std::time::Duration;

use bullet_core::state::{InjectionStatus, StateSender, set_injection_status};
use bullet_platform::process::ProcessInstance;
use tracing::{debug, error, info, warn};

use crate::error::InjectError;
use crate::overlay::{OverlayConfig, OverlayManager};
use crate::overlay_process::{OverlayProcess, PatcherSignal};

pub use validation::{LeftoverGames, find_new_game, game_already_loading_excluding};

pub const DEFAULT_BUILD_TIMEOUT: Duration = Duration::from_secs(300);

pub const SAFE_HOOK_WINDOW: Duration = Duration::from_secs(2);

const LOADING_GAME_POLL: Duration = Duration::from_millis(500);

#[must_use]
pub fn game_already_loading() -> Option<(u32, Duration)> {
    game_already_loading_excluding(&HashSet::new())
}

const TERMINATED_EXTERNALLY: u32 = 0x4001_0004;

#[must_use]
pub fn closed_by_another_program(exit_code: i32) -> bool {
    exit_code as u32 == TERMINATED_EXTERNALLY
}

fn exit_code_hex(code: i32) -> String {
    format!("{:#010X}", code as u32)
}

async fn wait_out_loading_game_excluding(exclude: &HashSet<ProcessInstance>) {
    let waited = std::time::Instant::now();
    let mut reported = false;
    while let Some((pid, age)) = game_already_loading_excluding(exclude) {
        if !reported {
            reported = true;
            warn!(
                pid,
                age_ms = age.as_millis(),
                "The game was already loading when the patcher became ready; it is not hooked mid-load. The skin loads when the game starts again (reconnect)"
            );
        }
        tokio::time::sleep(LOADING_GAME_POLL).await;
    }
    if reported {
        info!(
            waited_ms = waited.elapsed().as_millis(),
            "The game that was already loading is gone; arming the patcher"
        );
    }
}

pub const DEFAULT_ARM_TIMEOUT: Duration = Duration::from_secs(10);

pub const DEFAULT_HOOK_TIMEOUT: Duration = Duration::from_secs(40);

pub const DEFAULT_LATE_BUDGET: Duration = Duration::from_secs(60);

pub const LATE_BUDGET_LIMIT: Duration = Duration::from_secs(180);

type EngineFiles = (
    crate::provider::ProviderKind,
    Option<PathBuf>,
    Option<PathBuf>,
);

static ACCEPTED_ENGINE: std::sync::Mutex<Option<EngineFiles>> = std::sync::Mutex::new(None);

struct CancelOnDrop(std::sync::Arc<std::sync::atomic::AtomicBool>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

#[derive(Debug, Clone)]
pub struct PipelineConfig {
    pub provider_kind: crate::provider::ProviderKind,

    pub native_host_exe: Option<PathBuf>,

    pub native_dll_path: Option<PathBuf>,
    pub native_target: Option<NativeWindowTarget>,

    pub overlay_config: OverlayConfig,

    pub hook_timeout: Duration,

    pub build_timeout: Duration,

    pub late_budget: Duration,
}

#[derive(Debug, Clone)]
pub struct NativeWindowTarget {
    pub window_title: String,
    pub image_name: String,
}

pub struct InjectionOutcome {
    pub status: InjectionStatus,

    pub overlay: Option<OverlayProcess>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OverlayBuild {
    pub wad_files: usize,

    pub bytes: u64,

    pub elapsed: Duration,
}

pub struct InjectionPipeline {
    config: PipelineConfig,
    state_tx: Option<StateSender>,
}

impl InjectionPipeline {
    #[must_use]
    pub fn new(config: PipelineConfig, state_tx: Option<StateSender>) -> Self {
        Self { config, state_tx }
    }

    fn publish(&self, status: InjectionStatus) {
        if let Some(ref tx) = self.state_tx {
            set_injection_status(tx, status);
        }
    }

    fn validate_patcher_binaries(&self) -> Result<(), InjectError> {
        validation::validate_patcher_binaries(&self.config)
    }

    pub async fn execute(
        &self,
        mods: &[String],
        game_pid: u32,
    ) -> Result<InjectionOutcome, InjectError> {
        self.publish(InjectionStatus::Pending);

        info!(
            provider = ?self.config.provider_kind,
            pid = game_pid,
            mods = ?mods,
            "Starting injection pipeline"
        );

        self.require_game_integration()?;

        if let Err(e) = self.validate_patcher_binaries() {
            error!(provider = ?self.config.provider_kind, error = %e, "Injection aborted: the patcher files failed validation");
            self.publish(InjectionStatus::Failed {
                error: format!("injector validation error: {e}"),
            });
            return Err(e);
        }

        let started = std::time::Instant::now();
        match self.run_late(mods, started).await {
            Ok((status, overlay)) => {
                self.publish(status.clone());
                Ok(InjectionOutcome {
                    status,
                    overlay: Some(overlay),
                })
            }
            Err(e @ (InjectError::GameAlreadyLoading { .. } | InjectError::Cancelled)) => {
                if matches!(e, InjectError::Cancelled) {
                    info!(error = %e, "Injection cancelled");
                } else {
                    warn!(error = %e, "Injection skipped");
                }
                self.publish(InjectionStatus::Failed {
                    error: e.to_string(),
                });
                Err(e)
            }
            Err(e) => {
                error!(error = %e, "Injection failed");
                self.publish(InjectionStatus::Failed {
                    error: e.to_string(),
                });
                Err(e)
            }
        }
    }

    async fn run_late(
        &self,
        mods: &[String],
        started: std::time::Instant,
    ) -> Result<(InjectionStatus, OverlayProcess), InjectError> {
        let budget = self.config.late_budget.min(LATE_BUDGET_LIMIT);
        let remaining = |now: &std::time::Instant| budget.saturating_sub(now.elapsed());

        if self.config.provider_kind == crate::provider::ProviderKind::Ltf {
            self.prepare_ltf_summary(mods)?;
        } else if self.config.provider_kind == crate::provider::ProviderKind::OnDisk {
            info!("On-disk provider patches in place; the late path builds no overlay");
        } else {
            let build_timeout = self.config.build_timeout.min(remaining(&started));
            self.build_overlay(mods, build_timeout).await?;
        }

        if self.config.provider_kind != crate::provider::ProviderKind::OnDisk {
            if let Some((pid, age)) = game_already_loading() {
                let age_ms = u64::try_from(age.as_millis()).unwrap_or(u64::MAX);
                if bullet_platform::preferences::HOOK_LOADING_GAME.is_enabled() {
                    warn!(
                        pid,
                        age_ms, "The game is already loading on the late path; hooking it in place"
                    );
                } else {
                    return Err(InjectError::GameAlreadyLoading { age_ms });
                }
            }
        }

        let mut overlay = self.spawn_patcher(mods).await?;

        let hook_budget = self.config.hook_timeout.min(remaining(&started));
        let status = self.confirm_hook(&mut overlay, hook_budget).await;

        Ok((status, overlay))
    }

    pub async fn arm(
        &self,
        mods: &[String],
    ) -> Result<(OverlayProcess, OverlayBuild), InjectError> {
        self.arm_excluding(mods, &HashSet::new()).await
    }

    pub async fn arm_excluding(
        &self,
        mods: &[String],
        exclude_games: &HashSet<ProcessInstance>,
    ) -> Result<(OverlayProcess, OverlayBuild), InjectError> {
        self.publish(InjectionStatus::Pending);

        info!(provider = ?self.config.provider_kind, mods = ?mods, "Arming the patcher before the game starts");

        self.require_game_integration()?;

        if let Err(e) = self.validate_patcher_binaries() {
            error!(provider = ?self.config.provider_kind, error = %e, "Arming aborted: the patcher files failed validation");
            self.publish(InjectionStatus::Failed {
                error: format!("injector validation error: {e}"),
            });
            return Err(e);
        }
        let accepted = (
            self.config.provider_kind,
            self.config.native_host_exe.clone(),
            self.config.native_dll_path.clone(),
        );
        if crate::log_once::changed(&ACCEPTED_ENGINE, accepted) {
            info!(
                provider = ?self.config.provider_kind,
                host = ?self.config.native_host_exe,
                dll = ?self.config.native_dll_path,
                "Native engine files accepted"
            );
        } else {
            debug!(provider = ?self.config.provider_kind, "Native engine files accepted");
        }

        let build = if self.config.provider_kind == crate::provider::ProviderKind::Ltf {
            match self.prepare_ltf_summary(mods) {
                Ok(build) => build,
                Err(e) => {
                    error!(error = %e, "Arming aborted: LTF mod directories contain no injectable files");
                    self.publish(InjectionStatus::Failed {
                        error: e.to_string(),
                    });
                    return Err(e);
                }
            }
        } else if self.config.provider_kind == crate::provider::ProviderKind::OnDisk {
            info!(
                "On-disk provider patches the game WADs in place; no overlay is written and no loading game is awaited"
            );
            OverlayBuild {
                wad_files: 0,
                bytes: 0,
                elapsed: Duration::ZERO,
            }
        } else {
            match self.build_overlay(mods, self.config.build_timeout).await {
                Ok(build) => build,
                Err(e) => {
                    error!(error = %e, "Arming aborted: the overlay could not be built");
                    self.publish(InjectionStatus::Failed {
                        error: e.to_string(),
                    });
                    return Err(e);
                }
            }
        };

        if self.config.provider_kind == crate::provider::ProviderKind::OnDisk {
            debug!("On-disk provider skips the loading-game wait");
        } else if bullet_platform::preferences::HOOK_LOADING_GAME.is_enabled() {
            if let Some((pid, age)) = game_already_loading_excluding(exclude_games) {
                warn!(
                    pid,
                    age_ms = age.as_millis(),
                    "A game is already loading; arming the host to hook it in place instead of waiting it out"
                );
            }
        } else {
            wait_out_loading_game_excluding(exclude_games).await;
        }

        let mut overlay = match self.spawn_patcher(mods).await {
            Ok(overlay) => overlay,
            Err(e) => {
                error!(error = %e, "Arming aborted: the patcher could not be started");
                self.publish(InjectionStatus::Failed {
                    error: e.to_string(),
                });
                return Err(e);
            }
        };

        let arm_started = std::time::Instant::now();
        match overlay
            .wait_for(PatcherSignal::Armed, DEFAULT_ARM_TIMEOUT)
            .await
        {
            Ok(_) => {
                let arm_wait_ms =
                    u64::try_from(arm_started.elapsed().as_millis()).unwrap_or(u64::MAX);
                if self.config.provider_kind == crate::provider::ProviderKind::OnDisk {
                    info!(
                        provider = ?self.config.provider_kind,
                        arm_wait_ms,
                        "Patcher armed and watching for the game"
                    );
                } else {
                    info!(
                        provider = ?self.config.provider_kind,
                        arm_wait_ms,
                        wad_files = build.wad_files,
                        overlay_bytes = build.bytes,
                        build_ms = build.elapsed.as_millis(),
                        "Patcher armed and watching for the game"
                    );
                }
                Ok((overlay, build))
            }
            Err(e) => {
                let exit = overlay.exited_within(Duration::from_millis(500)).await;
                error!(
                    error = %e,
                    exit_code = ?exit,
                    exit_code_hex = ?exit.map(exit_code_hex),
                    closed_by_another_program = exit.is_some_and(closed_by_another_program),
                    "The patcher never reported that it is watching for the game; the skin will not load"
                );
                self.publish(match exit {
                    Some(code) => InjectionStatus::PatcherExited { code },
                    None => InjectionStatus::Failed {
                        error: format!("patcher failed to arm: {e}"),
                    },
                });
                Err(e)
            }
        }
    }
}

mod overlay;
mod spawn;
mod validation;

#[cfg(test)]
mod tests;
