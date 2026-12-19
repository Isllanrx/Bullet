use bullet_core::supervisor::Supervisor;
use bullet_inject::overlay_process::OverlayProcess;
use tracing::{debug, info};

pub(super) struct LiveRestoreTracker {
    due: Option<tokio::time::Instant>,
}

impl LiveRestoreTracker {
    pub(super) fn new() -> Self {
        Self { due: None }
    }

    pub(super) fn arm_for_match(&mut self, overlay: Option<&OverlayProcess>) {
        self.due = None;
        let Some(overlay) = overlay else {
            return;
        };
        if !overlay.supports_live_restore() {
            return;
        }
        self.due = Some(tokio::time::Instant::now());
        info!(
            "Game process started; the on-disk WAD restore waits for the loading marker, then returns the originals"
        );
    }

    pub(super) fn cancel(&mut self) {
        if self.due.is_some() {
            debug!("Cancelled the pending on-disk WAD restore schedule");
        }
        self.due = None;
    }

    pub(super) fn due(&self) -> Option<tokio::time::Instant> {
        self.due
    }

    pub(super) fn fire(
        &mut self,
        active_overlay: &mut Option<OverlayProcess>,
        helpers: &mut Supervisor,
    ) {
        self.due = None;
        let Some(hook) = active_overlay
            .as_mut()
            .and_then(OverlayProcess::take_live_restore)
        else {
            return;
        };
        info!(
            "Watching the game's loading marker; the original game WADs return a few seconds after it, or on the fallback"
        );
        helpers.spawn_oneshot("on-disk-live-restore", move |_| async move {
            let all_restored = hook().await;
            debug!(all_restored, "On-disk live WAD restore task finished");
        });
    }
}

pub(super) async fn wait_until(due: Option<tokio::time::Instant>) {
    match due {
        Some(due) => tokio::time::sleep_until(due).await,
        None => std::future::pending::<()>().await,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use tokio::sync::mpsc;
    use tokio_util::sync::CancellationToken;

    use super::*;

    #[tokio::test]
    async fn arming_at_game_start_fires_the_restore_without_waiting_for_match_entry() {
        let mut tracker = LiveRestoreTracker::new();
        let fired = Arc::new(AtomicBool::new(false));
        let fired_bg = Arc::clone(&fired);
        let (_tx, rx) = mpsc::unbounded_channel();
        let overlay = OverlayProcess::from_managed_session_for_test(
            rx,
            Box::new(move || {
                Box::pin(async move {
                    fired_bg.store(true, Ordering::SeqCst);
                    true
                })
            }),
        );
        let mut active = Some(overlay);
        tracker.arm_for_match(active.as_ref());
        assert!(tracker.due().is_some());

        wait_until(tracker.due()).await;
        let mut supervisor = Supervisor::new(CancellationToken::new());
        tracker.fire(&mut active, &mut supervisor);
        supervisor.shutdown().await;
        assert!(fired.load(Ordering::SeqCst));
        assert!(active.as_ref().is_some_and(|o| !o.supports_live_restore()));
    }

    #[tokio::test]
    async fn cancel_prevents_firing_when_the_match_ends_early() {
        let mut tracker = LiveRestoreTracker::new();
        let (_tx, rx) = mpsc::unbounded_channel();
        let overlay = OverlayProcess::from_managed_session_for_test(
            rx,
            Box::new(|| Box::pin(async { true })),
        );
        tracker.arm_for_match(Some(&overlay));
        assert!(tracker.due().is_some());
        tracker.cancel();
        assert!(tracker.due().is_none());
    }
}
