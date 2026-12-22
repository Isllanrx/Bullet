use std::path::{Path, PathBuf};

use crate::ltf::ManagerInstallState;
use crate::provider::{
    InjectionProvider, LTF_BRIDGE_DLL, LTF_LAUNCHER_EXE, NATIVE_DLL_FILE, NATIVE_HOST_EXE,
    ProviderDescriptor, ProviderHealth, ProviderKind, ltk,
};

pub const PROVIDER_ENV: &str = "BULLET_PROVIDER";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ProviderPolicy {
    #[default]
    Auto,
    PreferLtf,
    PreferLtkStandalone,
    Force(ProviderKind),
}

#[must_use]
pub fn policy_from_env() -> ProviderPolicy {
    let Ok(raw) = std::env::var(PROVIDER_ENV) else {
        return ProviderPolicy::Auto;
    };
    parse_policy(&raw)
}

#[must_use]
pub fn parse_policy(raw: &str) -> ProviderPolicy {
    match raw.trim().to_ascii_lowercase().as_str() {
        "ltf" | "manager" | "ltk" => ProviderPolicy::Force(ProviderKind::Ltf),
        "standalone" | "ltk-standalone" | "ltk_standalone" => {
            ProviderPolicy::Force(ProviderKind::LtkStandalone)
        }
        "prefer-standalone" => ProviderPolicy::PreferLtkStandalone,
        "prefer-ltf" => ProviderPolicy::PreferLtf,
        "native" | "lab" => ProviderPolicy::Force(ProviderKind::Native),
        "macos" => ProviderPolicy::Force(ProviderKind::MacOs),
        "ondisk" | "on-disk" | "wadalign" => ProviderPolicy::Force(ProviderKind::OnDisk),
        _ => ProviderPolicy::Auto,
    }
}

#[derive(Debug, Clone)]
pub struct ProviderSelectionContext {
    pub tools_dirs: Vec<PathBuf>,
    pub game_dir: PathBuf,
    pub policy: ProviderPolicy,
    pub check_system_standalone: bool,
    pub ltf_linked: bool,
    pub manager_state: Option<ManagerInstallState>,
}

impl ProviderSelectionContext {
    #[must_use]
    pub fn discover(tools_dirs: Vec<PathBuf>, game_dir: PathBuf) -> Self {
        Self {
            tools_dirs,
            game_dir,
            policy: policy_from_env(),
            check_system_standalone: true,
            ltf_linked: crate::ltf::IS_LINKED,
            manager_state: ltk::manager_state(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderSelection {
    pub chosen: Option<ProviderDescriptor>,
    pub diagnostics: Vec<ProviderHealth>,
}

impl ProviderSelection {
    #[must_use]
    pub fn provider(&self) -> Option<InjectionProvider> {
        self.chosen
            .as_ref()
            .map(|d| InjectionProvider::from_kind(d.kind))
    }

    #[must_use]
    pub fn summary(&self) -> String {
        self.diagnostics
            .iter()
            .map(|h| match h {
                ProviderHealth::Ready(d) => format!("{}=ready", d.name),
                ProviderHealth::Degraded {
                    descriptor,
                    warning,
                } => {
                    format!("{}=degraded({warning})", descriptor.name)
                }
                ProviderHealth::Unavailable { kind, reason } => {
                    format!("{kind:?}=unavailable({reason})")
                }
            })
            .collect::<Vec<_>>()
            .join("; ")
    }
}

pub struct ProviderSelector;

impl ProviderSelector {
    #[must_use]
    pub fn resolve(ctx: &ProviderSelectionContext) -> ProviderSelection {
        let mut order: Vec<ProviderKind> = match ctx.policy {
            ProviderPolicy::Force(kind) => vec![kind],
            ProviderPolicy::PreferLtkStandalone => {
                if cfg!(target_os = "macos") {
                    vec![ProviderKind::MacOs, ProviderKind::Ltf]
                } else {
                    vec![ProviderKind::LtkStandalone, ProviderKind::Ltf]
                }
            }
            ProviderPolicy::Auto => {
                if cfg!(target_os = "macos") {
                    vec![ProviderKind::Ltf, ProviderKind::MacOs]
                } else {
                    vec![
                        ProviderKind::OnDisk,
                        ProviderKind::Ltf,
                        ProviderKind::LtkStandalone,
                    ]
                }
            }
            ProviderPolicy::PreferLtf => {
                if cfg!(target_os = "macos") {
                    vec![ProviderKind::Ltf, ProviderKind::MacOs]
                } else {
                    vec![ProviderKind::Ltf, ProviderKind::LtkStandalone]
                }
            }
        };
        if !super::LTK_ENABLED && !matches!(ctx.policy, ProviderPolicy::Force(_)) {
            order.retain(|kind| !matches!(kind, ProviderKind::Ltf | ProviderKind::LtkStandalone));
        }

        let mut diagnostics = Vec::with_capacity(order.len());
        let mut chosen = None;

        for kind in order {
            let health = probe_provider(kind, ctx);
            if chosen.is_none()
                && let Some(desc) = health.descriptor()
            {
                chosen = Some(desc.clone());
            }
            diagnostics.push(health);
        }

        let selection = ProviderSelection {
            chosen,
            diagnostics,
        };
        super::log_selection(ctx.policy, &selection);
        selection
    }
}

fn probe_provider(kind: ProviderKind, ctx: &ProviderSelectionContext) -> ProviderHealth {
    match kind {
        ProviderKind::Ltf => ltk::probe_ltf(ctx),
        ProviderKind::LtkStandalone => ltk::probe_ltk_standalone(ctx),
        ProviderKind::Native => probe_native(ctx),
        ProviderKind::MacOs => probe_macos(),
        ProviderKind::OnDisk => probe_on_disk(ctx),
        ProviderKind::Mock => ProviderHealth::Ready(ProviderDescriptor {
            kind: ProviderKind::Mock,
            name: InjectionProvider::Mock.name(),
            host_exe: None,
            dll_path: None,
            capabilities: InjectionProvider::Mock.capabilities(),
        }),
    }
}

fn probe_native(ctx: &ProviderSelectionContext) -> ProviderHealth {
    let Some((host, dll)) = find_pair(&ctx.tools_dirs, NATIVE_HOST_EXE, NATIVE_DLL_FILE) else {
        return ProviderHealth::Unavailable {
            kind: ProviderKind::Native,
            reason: format!("{NATIVE_HOST_EXE} and {NATIVE_DLL_FILE} not found"),
        };
    };
    for file in [&host, &dll] {
        if let Err(e) = crate::trust::verify_native_file(file) {
            return ProviderHealth::Unavailable {
                kind: ProviderKind::Native,
                reason: e.to_string(),
            };
        }
    }
    ProviderHealth::Degraded {
        descriptor: ProviderDescriptor {
            kind: ProviderKind::Native,
            name: InjectionProvider::Native.name(),
            host_exe: Some(host),
            dll_path: Some(dll),
            capabilities: InjectionProvider::Native.capabilities(),
        },
        warning: "laboratory / explicit native engine mode".into(),
    }
}

fn probe_macos() -> ProviderHealth {
    if cfg!(target_os = "macos") {
        ProviderHealth::Ready(ProviderDescriptor {
            kind: ProviderKind::MacOs,
            name: InjectionProvider::MacOs.name(),
            host_exe: None,
            dll_path: None,
            capabilities: InjectionProvider::MacOs.capabilities(),
        })
    } else {
        ProviderHealth::Unavailable {
            kind: ProviderKind::MacOs,
            reason: "only supported on macOS".into(),
        }
    }
}

fn probe_on_disk(ctx: &ProviderSelectionContext) -> ProviderHealth {
    let data_dir = ctx.game_dir.join("DATA").join("FINAL");
    if !data_dir.is_dir() {
        return ProviderHealth::Unavailable {
            kind: ProviderKind::OnDisk,
            reason: "game DATA/FINAL directory not found".into(),
        };
    }
    ProviderHealth::Ready(ProviderDescriptor {
        kind: ProviderKind::OnDisk,
        name: InjectionProvider::OnDisk.name(),
        host_exe: None,
        dll_path: None,
        capabilities: InjectionProvider::OnDisk.capabilities(),
    })
}

pub(super) fn find_pair(
    dirs: &[PathBuf],
    host_name: &str,
    dll_name: &str,
) -> Option<(PathBuf, PathBuf)> {
    for dir in dirs {
        let host = dir.join(host_name);
        let dll = dir.join(dll_name);
        if host.is_file() && dll.is_file() {
            return Some((host, dll));
        }
    }
    None
}

#[must_use]
pub fn dir_has_any_valid_pair(dir: &Path) -> bool {
    [
        (LTF_LAUNCHER_EXE, LTF_BRIDGE_DLL),
        (NATIVE_HOST_EXE, NATIVE_DLL_FILE),
    ]
    .iter()
    .any(|(host, dll)| dir.join(host).is_file() && dir.join(dll).is_file())
        || ltk::standalone_pair_in(dir).is_some()
}
