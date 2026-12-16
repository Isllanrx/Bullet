use std::time::{Duration, Instant};

use bullet_core::state::InjectionStatus;
use tracing::{error, info, warn};

use super::{closed_by_another_program, exit_code_hex};
use crate::error::InjectError;
use crate::overlay_process::{OverlayProcess, PatcherSignal};
use crate::provider::InjectionProvider;

fn ms(since: Instant) -> u64 {
    u64::try_from(since.elapsed().as_millis()).unwrap_or(u64::MAX)
}

impl super::InjectionPipeline {
    pub(super) async fn spawn_patcher(
        &self,
        mods: &[String],
    ) -> Result<OverlayProcess, InjectError> {
        InjectionProvider::from_kind(self.config.provider_kind)
            .spawn(&self.config, mods, self.state_tx.clone())
            .await
    }

    pub async fn confirm_hook(
        &self,
        overlay: &mut OverlayProcess,
        budget: Duration,
    ) -> InjectionStatus {
        let waited = Instant::now();
        let budget_ms = u64::try_from(budget.as_millis()).unwrap_or(u64::MAX);

        if budget.is_zero() {
            warn!(
                budget_ms,
                "Late-path budget already spent; not waiting for the hook"
            );
            return InjectionStatus::Unconfirmed;
        }

        let result = overlay.wait_for(PatcherSignal::Hooked, budget).await;

        match result {
            Ok(()) => {
                info!(
                    elapsed_ms = ms(waited),
                    budget_ms, "Hook confirmed by the patcher before resuming the game"
                );
                InjectionStatus::Confirmed
            }
            Err(InjectError::HookFailed) => {
                error!(
                    elapsed_ms = ms(waited),
                    budget_ms, "The patcher reported a failure; the overlay is not active"
                );
                InjectionStatus::Failed {
                    error: InjectError::HookFailed.to_string(),
                }
            }
            Err(e) => {
                if let Some(code) = overlay.exited_within(Duration::from_millis(500)).await {
                    warn!(
                        exit_code = code,
                        exit_code_hex = %exit_code_hex(code),
                        closed_by_another_program = closed_by_another_program(code),
                        elapsed_ms = ms(waited),
                        "The patcher exited before confirming the hook; the overlay is not active"
                    );
                    return InjectionStatus::PatcherExited { code };
                }

                warn!(
                    error = %e,
                    elapsed_ms = ms(waited),
                    budget_ms,
                    "Hook not confirmed; resuming the game and reporting Unconfirmed"
                );
                InjectionStatus::Unconfirmed
            }
        }
    }
}
