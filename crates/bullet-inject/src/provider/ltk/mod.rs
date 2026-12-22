use std::path::{Path, PathBuf};

use bullet_core::state::StateSender;
use tracing::debug;

use super::compat::{InjectorProvider, ProviderStatus};
use super::selector::{ProviderSelectionContext, find_pair};
use super::{
    InjectionProvider, LTF_BRIDGE_DLL, LTF_LAUNCHER_EXE, ProviderDescriptor, ProviderHealth,
    ProviderKind, require_host_and_dll, verify_existing_files,
};
use crate::error::InjectError;
use crate::ltf::ManagerInstallState;
use crate::overlay_process::OverlayProcess;
use crate::overlay_process::eol::inspect_standalone_dll;
use crate::pipeline::{InjectionOutcome, PipelineConfig};

pub const STANDALONE_HOST_EXE: &str = "ltk_patcher_host.exe";
pub const STANDALONE_DLL_FILE: &str = "ltk_patcher_dll.dll";

pub(super) const BRIDGE_PREWARM: bool = crate::ltf::IS_LINKED;

pub(super) fn manager_state() -> Option<ManagerInstallState> {
    Some(crate::ltf::check_manager_install())
}

pub(super) fn probe_ltf(ctx: &ProviderSelectionContext) -> ProviderHealth {
    if !ctx.ltf_linked && !cfg!(target_os = "macos") {
        return ProviderHealth::Unavailable {
            kind: ProviderKind::Ltf,
            reason: "private LTK bridge module is not linked in this build".into(),
        };
    }
    let Some((launcher, bridge)) = find_pair(&ctx.tools_dirs, LTF_LAUNCHER_EXE, LTF_BRIDGE_DLL)
    else {
        return ProviderHealth::Unavailable {
            kind: ProviderKind::Ltf,
            reason: format!("{LTF_LAUNCHER_EXE} and {LTF_BRIDGE_DLL} not found in tools folders"),
        };
    };
    for file in [&launcher, &bridge] {
        if let Err(e) = crate::trust::verify_native_file(file) {
            return ProviderHealth::Unavailable {
                kind: ProviderKind::Ltf,
                reason: e.to_string(),
            };
        }
    }
    let descriptor = ProviderDescriptor {
        kind: ProviderKind::Ltf,
        name: InjectionProvider::Ltf.name(),
        host_exe: Some(launcher),
        dll_path: Some(bridge),
        capabilities: InjectionProvider::Ltf.capabilities(),
    };
    match &ctx.manager_state {
        Some(ManagerInstallState::Ready { .. }) => ProviderHealth::Ready(descriptor),
        Some(ManagerInstallState::Outdated { found, .. }) => ProviderHealth::Degraded {
            descriptor,
            warning: format!(
                "Mod Manager {}.{}.{} is outdated",
                found.0, found.1, found.2
            ),
        },
        Some(ManagerInstallState::Missing) | None => ProviderHealth::Unavailable {
            kind: ProviderKind::Ltf,
            reason: "Mod Manager (ltk-manager.exe) is not installed".into(),
        },
    }
}

pub(super) fn probe_ltk_standalone(ctx: &ProviderSelectionContext) -> ProviderHealth {
    let pair = if ctx.check_system_standalone {
        discover_standalone_pair(&ctx.tools_dirs)
    } else {
        find_pair(&ctx.tools_dirs, STANDALONE_HOST_EXE, STANDALONE_DLL_FILE)
    };
    let Some((host, dll)) = pair else {
        return ProviderHealth::Unavailable {
            kind: ProviderKind::LtkStandalone,
            reason: format!("{STANDALONE_HOST_EXE} and {STANDALONE_DLL_FILE} not found"),
        };
    };
    if let Err(e) = inspect_standalone_dll(&dll, &ctx.game_dir) {
        debug!(host = %host.display(), dll = %dll.display(), error = %e, "LTK standalone pair rejected");
        let reason = match e {
            InjectError::HostRefused { code } => {
                format!("standalone DLL refuses non-Manager hosts ({code})")
            }
            InjectError::DllEolExpired {
                dll_limit,
                game_timestamp,
            } => format!(
                "standalone DLL expired (limit 0x{dll_limit:08x} < game 0x{game_timestamp:08x})"
            ),
            other => other.to_string(),
        };
        return ProviderHealth::Unavailable {
            kind: ProviderKind::LtkStandalone,
            reason,
        };
    }
    ProviderHealth::Ready(ProviderDescriptor {
        kind: ProviderKind::LtkStandalone,
        name: InjectionProvider::LtkStandalone.name(),
        host_exe: Some(host),
        dll_path: Some(dll),
        capabilities: InjectionProvider::LtkStandalone.capabilities(),
    })
}

#[must_use]
pub fn standalone_pair_in(dir: &Path) -> Option<(PathBuf, PathBuf)> {
    find_pair(
        std::slice::from_ref(&dir.to_path_buf()),
        STANDALONE_HOST_EXE,
        STANDALONE_DLL_FILE,
    )
}

#[must_use]
pub fn discover_standalone_pair(tools_dirs: &[PathBuf]) -> Option<(PathBuf, PathBuf)> {
    if let Some(pair) = find_pair(tools_dirs, STANDALONE_HOST_EXE, STANDALONE_DLL_FILE) {
        debug!(host = %pair.0.display(), "LTK standalone pair found in the tools folders");
        return Some(pair);
    }

    let mut extra_dirs = Vec::new();
    if let Ok(appdata) = std::env::var("APPDATA") {
        let patcher_root = PathBuf::from(appdata)
            .join("dev.leaguetoolkit.manager")
            .join("patcher");
        extra_dirs.push(patcher_root.clone());
        let listed = std::fs::read_dir(&patcher_root).inspect_err(|e| {
            debug!(dir = %patcher_root.display(), error = %e, "Mod Manager patcher folder not listed");
        });
        if let Ok(entries) = listed {
            let mut subdirs: Vec<(std::time::SystemTime, PathBuf)> = entries
                .filter_map(Result::ok)
                .filter(|e| e.file_type().is_ok_and(|ft| ft.is_dir()))
                .map(|e| {
                    let mtime = e
                        .metadata()
                        .and_then(|m| m.modified())
                        .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
                    (mtime, e.path())
                })
                .collect();
            subdirs.sort_by_key(|a| std::cmp::Reverse(a.0));
            extra_dirs.extend(subdirs.into_iter().map(|(_, p)| p));
        }
    }
    if let Ok(pf) = std::env::var("PROGRAMFILES") {
        extra_dirs.push(PathBuf::from(pf).join("LTK Manager"));
    }

    let found = find_pair(&extra_dirs, STANDALONE_HOST_EXE, STANDALONE_DLL_FILE);
    debug!(
        searched = tools_dirs.len() + extra_dirs.len(),
        picked = ?found.as_ref().map(|(host, _)| host),
        "LTK standalone discovery finished"
    );
    found
}

pub(super) fn validate_ltf() -> Result<(), InjectError> {
    if !crate::ltf::IS_LINKED && !cfg!(target_os = "macos") {
        return Err(InjectError::Process(
            "Private LTK bridge module is not linked in this build".into(),
        ));
    }
    if crate::ltf::find_manager_manager().is_none() {
        return Err(InjectError::Process(
            "Mod Manager (ltk-manager.exe) is not installed on this system".into(),
        ));
    }
    Ok(())
}

pub(super) fn validate_standalone(config: &PipelineConfig) -> Result<(), InjectError> {
    let (host_exe, dll_path) = require_host_and_dll(config, "LTK standalone")?;
    verify_existing_files(&[("host", host_exe), ("DLL", dll_path)], "LTK standalone")?;
    inspect_standalone_dll(dll_path, &config.overlay_config.game_dir)?;
    Ok(())
}

pub(super) async fn spawn_ltf(
    config: &PipelineConfig,
    mods: &[String],
    state_tx: Option<StateSender>,
) -> Result<OverlayProcess, InjectError> {
    let tools_dirs =
        bullet_platform::paths::tools_dir_candidates(&config.overlay_config.overlay_dir);
    crate::ltf::spawn_ltf_patcher(&tools_dirs, &config.overlay_config.mods_dir, mods, state_tx)
        .await
}

pub(super) async fn spawn_standalone(
    config: &PipelineConfig,
) -> Result<OverlayProcess, InjectError> {
    let (host_exe, _) = require_host_and_dll(config, "LTK standalone")?;
    OverlayProcess::spawn_ltk_standalone_host(host_exe, &config.overlay_config.overlay_dir).await
}

#[derive(Debug, Default)]
pub struct LtkStandaloneProvider;

impl LtkStandaloneProvider {
    #[must_use]
    pub fn new() -> Self {
        Self
    }
}

impl InjectorProvider for LtkStandaloneProvider {
    fn name(&self) -> &'static str {
        InjectionProvider::LtkStandalone.name()
    }

    fn kind(&self) -> ProviderKind {
        ProviderKind::LtkStandalone
    }

    fn check_compatibility(&self, host_path: &Path, dll_path: &Path) -> ProviderStatus {
        if !host_path.is_file() {
            return ProviderStatus::Unsupported {
                reason: format!("LTK standalone host not found at {}", host_path.display()),
            };
        }
        if !dll_path.is_file() {
            return ProviderStatus::Unsupported {
                reason: format!("LTK standalone DLL not found at {}", dll_path.display()),
            };
        }
        match inspect_standalone_dll(dll_path, Path::new("")) {
            Ok(_) => ProviderStatus::Ready,
            Err(InjectError::HostRefused { code }) => ProviderStatus::Untrusted {
                reason: format!("DLL refuses non-Manager hosts ({code})"),
            },
            Err(e) => ProviderStatus::Unsupported {
                reason: e.to_string(),
            },
        }
    }

    async fn execute(
        &self,
        config: &PipelineConfig,
        mods: &[String],
        game_pid: u32,
    ) -> Result<InjectionOutcome, InjectError> {
        debug!(
            provider = self.name(),
            game_pid, "Executing LTK Standalone Provider"
        );
        let mut standalone_config = config.clone();
        standalone_config.provider_kind = ProviderKind::LtkStandalone;
        crate::pipeline::InjectionPipeline::new(standalone_config, None)
            .execute(mods, game_pid)
            .await
    }
}

#[derive(Debug, Default)]
pub struct LtfProvider;

impl LtfProvider {
    #[must_use]
    pub fn new() -> Self {
        Self
    }
}

impl InjectorProvider for LtfProvider {
    fn name(&self) -> &'static str {
        InjectionProvider::Ltf.name()
    }

    fn kind(&self) -> ProviderKind {
        ProviderKind::Ltf
    }

    fn check_compatibility(&self, _host_path: &Path, _dll_path: &Path) -> ProviderStatus {
        if !crate::ltf::IS_LINKED && !cfg!(target_os = "macos") {
            return ProviderStatus::Unsupported {
                reason: "Private LTK bridge module is not linked in this build".into(),
            };
        }
        if crate::ltf::find_manager_manager().is_none() {
            return ProviderStatus::Unsupported {
                reason: "Mod Manager is not installed on this system".into(),
            };
        }
        ProviderStatus::Ready
    }

    async fn execute(
        &self,
        config: &PipelineConfig,
        mods: &[String],
        game_pid: u32,
    ) -> Result<InjectionOutcome, InjectError> {
        debug!(
            provider = self.name(),
            game_pid, "Executing LTF Bridge Provider"
        );
        let mut ltf_config = config.clone();
        ltf_config.provider_kind = ProviderKind::Ltf;
        crate::pipeline::InjectionPipeline::new(ltf_config, None)
            .execute(mods, game_pid)
            .await
    }
}

#[cfg(test)]
mod tests;
