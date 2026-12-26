use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use bullet_core::phase::GamePhase;
use bullet_core::state::{InjectionStatus, StateReceiver, StateSender, set_injection_status};
use bullet_inject::overlay::OverlayConfig;
use bullet_inject::pipeline::{InjectionPipeline, LeftoverGames, PipelineConfig};
use bullet_platform::paths::{data_dir, state_dir, tools_dir_candidates};
use bullet_platform::process::{ProcessFinder, ProcessInstance};
use tokio_util::sync::CancellationToken;
use tracing::{debug, error, info, warn};

mod arm;
mod lifecycle;
mod live_restore;
mod prepare;
mod session;
mod support;
mod warm;
pub(crate) use support::{ARM_DEBOUNCE, GAME_PROCESS_POLL, INITIAL_ARM_DEBOUNCE};

use arm::{arm_key, arming};
use arm_key::{
    ArmDecision, ArmKey, ArmRequest, LobbyArm, WantedSkin, arm_decision, arms_in_lobby, build_key,
    is_classic, lobby_arm_in_champ_select, lobby_mods_fingerprint, lobby_overlay_serves,
    party_skins, should_disarm, wanted_skin_when,
};
use arming::{ArmedPatcher, Arming, next_armed};
pub use paths::{ResolvedPaths, ToolsSource, required_tool_files, tools_ready};
use prepare::paths;
use session::resume_for_reconnect;
use support::{match_ended, note_wanted};

static LAST_PROVIDER: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
static LAST_MISSING_GAME_DIR: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

fn changed_since_last(slot: &std::sync::Mutex<Option<String>>, key: String) -> bool {
    let mut last = slot
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if last.as_deref() == Some(key.as_str()) {
        return false;
    }
    *last = Some(key);
    true
}

pub struct InjectionTrigger {
    state_tx: StateSender,
    state_rx: StateReceiver,
    paths: ResolvedPaths,
    cleanups: session::Cleanups,
}

impl InjectionTrigger {
    pub fn new(state_tx: StateSender, state_rx: StateReceiver, paths: ResolvedPaths) -> Self {
        Self {
            state_tx,
            state_rx,
            paths,
            cleanups: session::Cleanups::new(),
        }
    }
}

#[cfg(test)]
mod tests;
