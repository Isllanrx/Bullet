use std::path::{Path, PathBuf};

use bullet_core::state::StateSender;

use super::selector::ProviderSelectionContext;
use super::{ProviderHealth, ProviderKind};
use crate::error::InjectError;
use crate::ltf::ManagerInstallState;
use crate::overlay_process::OverlayProcess;
use crate::pipeline::PipelineConfig;

const NOT_BUILT: &str = "this provider is not included in this build";

pub(super) const BRIDGE_PREWARM: bool = false;

pub(super) fn manager_state() -> Option<ManagerInstallState> {
    None
}

fn unavailable(kind: ProviderKind) -> ProviderHealth {
    ProviderHealth::Unavailable {
        kind,
        reason: NOT_BUILT.into(),
    }
}

fn not_built() -> InjectError {
    InjectError::Process(NOT_BUILT.into())
}

pub(super) fn probe_ltf(_ctx: &ProviderSelectionContext) -> ProviderHealth {
    unavailable(ProviderKind::Ltf)
}

pub(super) fn probe_ltk_standalone(_ctx: &ProviderSelectionContext) -> ProviderHealth {
    unavailable(ProviderKind::LtkStandalone)
}

#[must_use]
pub fn standalone_pair_in(_dir: &Path) -> Option<(PathBuf, PathBuf)> {
    None
}

#[must_use]
pub fn discover_standalone_pair(_tools_dirs: &[PathBuf]) -> Option<(PathBuf, PathBuf)> {
    None
}

pub(super) fn validate_ltf() -> Result<(), InjectError> {
    Err(not_built())
}

pub(super) fn validate_standalone(_config: &PipelineConfig) -> Result<(), InjectError> {
    Err(not_built())
}

pub(super) async fn spawn_ltf(
    _config: &PipelineConfig,
    _mods: &[String],
    _state_tx: Option<StateSender>,
) -> Result<OverlayProcess, InjectError> {
    Err(not_built())
}

pub(super) async fn spawn_standalone(
    _config: &PipelineConfig,
) -> Result<OverlayProcess, InjectError> {
    Err(not_built())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::{InjectionProvider, ProviderPolicy, ProviderSelector};

    fn context(policy: ProviderPolicy) -> ProviderSelectionContext {
        ProviderSelectionContext {
            tools_dirs: vec![],
            game_dir: PathBuf::from("/nonexistent/game"),
            policy,
            check_system_standalone: true,
            ltf_linked: true,
            manager_state: None,
        }
    }

    #[test]
    fn auto_never_probes_a_patcher_provider() {
        let selection = ProviderSelector::resolve(&context(ProviderPolicy::Auto));
        assert!(selection.diagnostics.iter().all(|health| !matches!(
            health,
            ProviderHealth::Unavailable {
                kind: ProviderKind::Ltf | ProviderKind::LtkStandalone,
                ..
            }
        )));
    }

    #[test]
    fn forced_patcher_providers_are_unavailable() {
        for kind in [ProviderKind::Ltf, ProviderKind::LtkStandalone] {
            let selection = ProviderSelector::resolve(&context(ProviderPolicy::Force(kind)));
            assert!(selection.chosen.is_none());
            assert!(selection.summary().contains(NOT_BUILT));
        }
    }

    #[test]
    fn patcher_files_are_never_discovered() {
        assert!(discover_standalone_pair(&[]).is_none());
        assert!(standalone_pair_in(Path::new(".")).is_none());
        assert!(manager_state().is_none());
        assert!(!InjectionProvider::Ltf.capabilities().supports_prewarm);
    }

    #[tokio::test]
    async fn patcher_providers_refuse_to_validate_and_spawn() {
        let config = PipelineConfig {
            provider_kind: ProviderKind::Ltf,
            native_host_exe: None,
            native_dll_path: None,
            native_target: None,
            overlay_config: crate::overlay::OverlayConfig {
                overlay_dir: PathBuf::from("overlay"),
                mods_dir: PathBuf::from("mods"),
                game_dir: PathBuf::from("game"),
            },
            hook_timeout: std::time::Duration::from_secs(1),
            build_timeout: std::time::Duration::from_secs(1),
            late_budget: std::time::Duration::from_secs(1),
        };
        for provider in [InjectionProvider::Ltf, InjectionProvider::LtkStandalone] {
            assert!(provider.validate_binaries(&config).is_err());
            assert!(provider.spawn(&config, &[], None).await.is_err());
        }
    }
}
