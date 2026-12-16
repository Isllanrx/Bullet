use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use bullet_platform::watch::{FolderWatch, WatchOutcome};
use tokio_util::sync::CancellationToken;
use tracing::{debug, warn};

use super::{CLIENT_WATCH_MAX_WAIT, FOLDER_CHANGE_THROTTLE, LcuObserver};
use crate::connection::request_log::elapsed_ms;
use crate::lockfile::{Lockfile, lockfile_folders};

impl LcuObserver {
    pub(super) async fn wait_for_client_watch(
        &self,
        folder_watch: &Arc<FolderWatch>,
        seen_dir: Option<&Path>,
        token: &CancellationToken,
    ) -> bool {
        let folders = lockfile_folders(self.explicit_lockfile.as_deref(), seen_dir);
        if folders.is_empty() {
            return false;
        }
        let watch = Arc::clone(folder_watch);
        let waker = folder_watch.waker();
        let explicit = self.explicit_lockfile.clone();
        let seen_owned = seen_dir.map(PathBuf::from);
        let folder_count = folders.len();
        let started = Instant::now();

        let watch_task = tokio::task::spawn_blocking(move || {
            watch.wait(&folders, CLIENT_WATCH_MAX_WAIT, || {
                Lockfile::discover_with_seen(explicit.as_deref(), seen_owned.as_deref()).is_ok()
            })
        });

        let outcome = tokio::select! {
            () = token.cancelled() => {
                waker.wake();
                return false;
            }
            joined = watch_task => joined.unwrap_or_else(|e| {
                warn!(error = %e, "Client folder watch task failed; falling back to polling");
                None
            }),
        };
        debug!(
            outcome = ?outcome,
            folders = folder_count,
            elapsed_ms = elapsed_ms(started),
            "Client folder watch finished"
        );

        match outcome {
            Some(WatchOutcome::Ready | WatchOutcome::Timeout) => true,
            Some(WatchOutcome::Changed) => {
                if let Some(rest) = FOLDER_CHANGE_THROTTLE.checked_sub(started.elapsed())
                    && !rest.is_zero()
                {
                    tokio::select! {
                        () = tokio::time::sleep(rest) => {}
                        () = token.cancelled() => return false,
                    }
                }
                true
            }
            Some(WatchOutcome::Woken) | None => false,
        }
    }
}
