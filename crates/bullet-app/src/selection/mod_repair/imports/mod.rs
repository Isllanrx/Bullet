use std::path::PathBuf;
use std::time::Duration;

use bullet_core::state::StateReceiver;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;
use tracing::error;

use super::{CustomModsNotice, repair_custom_mods};

const RETRY_WHILE_SCANNING: Duration = Duration::from_secs(2);

static IMPORTED: Notify = Notify::const_new();

pub fn note_import() {
    IMPORTED.notify_one();
}

#[derive(Debug, Clone)]
pub struct ImportChecks {
    pub roots: Vec<PathBuf>,
    pub game_dir: PathBuf,
    pub state_dir: PathBuf,
    pub notice: CustomModsNotice,
    pub state: StateReceiver,
}

impl ImportChecks {
    pub async fn run(self, token: CancellationToken) {
        while token
            .run_until_cancelled(IMPORTED.notified())
            .await
            .is_some()
        {
            while !self.check_once(&token).await {
                if token
                    .run_until_cancelled(tokio::time::sleep(RETRY_WHILE_SCANNING))
                    .await
                    .is_none()
                {
                    return;
                }
            }
        }
    }

    async fn check_once(&self, token: &CancellationToken) -> bool {
        let mut state = self.state.clone();
        let idle = token
            .run_until_cancelled(state.wait_for(|now| !crate::update_check::is_busy(now.phase)))
            .await
            .is_some_and(|seen| seen.is_ok());
        if !idle {
            return true;
        }
        let checks = self.clone();
        let cancelled = token.clone();
        let done = tokio::task::spawn_blocking(move || {
            let _background = bullet_platform::process::BackgroundThread::enter();
            repair_custom_mods(&checks.roots, &checks.game_dir, &checks.state_dir, &|| {
                cancelled.is_cancelled()
                    || crate::update_check::is_busy(checks.state.borrow().phase)
            })
        })
        .await;
        let report = match done {
            Ok(report) => report,
            Err(e) => {
                error!(error = %e, "The check of an imported custom mod stopped; it is checked at the next start");
                return true;
            }
        };
        if !report.repaired.is_empty() {
            crate::control_panel::bump_repair_epoch();
        }
        if let Some(totals) = report.totals {
            self.notice.set(totals);
        }
        !(report.scan_running || report.interrupted)
    }
}

#[cfg(test)]
mod tests;
