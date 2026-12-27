use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use tokio::process::{Child, ChildStdin};
use tokio::sync::mpsc;
use tracing::{debug, info, warn};

use crate::error::InjectError;
use io::stop_child;
pub(crate) use io::{HostOutput, read_host_output};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatcherSignal {
    Armed,
    Hooked,
    Failed,
}

pub type ShutdownHook = Box<
    dyn FnOnce() -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>>
        + Send
        + 'static,
>;

pub type LiveRestoreHook = Box<
    dyn FnOnce() -> std::pin::Pin<Box<dyn std::future::Future<Output = bool> + Send>>
        + Send
        + 'static,
>;

pub struct OverlayProcess {
    pub(crate) child: Option<Child>,
    pub(crate) _stdin: Option<ChildStdin>,
    pub(crate) signals: mpsc::UnboundedReceiver<PatcherSignal>,
    pub(crate) _stdout_reader: Option<tokio::task::JoinHandle<()>>,
    pub(crate) _stderr_reader: Option<tokio::task::JoinHandle<()>>,
    pub(crate) hooked: bool,
    pub(crate) shutdown_hook: Option<ShutdownHook>,
    pub(crate) live_restore_hook: Option<LiveRestoreHook>,
    pub(crate) live_restored: Option<Arc<AtomicBool>>,
    pub(crate) status_error_logged: bool,
}

const READER_DRAIN: Duration = Duration::from_millis(500);

impl OverlayProcess {
    #[must_use]
    pub fn from_subprocess(
        child: Child,
        stdin: Option<ChildStdin>,
        signals: mpsc::UnboundedReceiver<PatcherSignal>,
        stdout_reader: Option<tokio::task::JoinHandle<()>>,
        stderr_reader: Option<tokio::task::JoinHandle<()>>,
    ) -> Self {
        Self {
            child: Some(child),
            _stdin: stdin,
            signals,
            _stdout_reader: stdout_reader,
            _stderr_reader: stderr_reader,
            hooked: false,
            shutdown_hook: None,
            live_restore_hook: None,
            live_restored: None,
            status_error_logged: false,
        }
    }

    #[must_use]
    pub(crate) fn from_managed_session(
        signals: mpsc::UnboundedReceiver<PatcherSignal>,
        monitor_task: Option<tokio::task::JoinHandle<()>>,
        shutdown_hook: Option<ShutdownHook>,
    ) -> Self {
        Self {
            child: None,
            _stdin: None,
            signals,
            _stdout_reader: monitor_task,
            _stderr_reader: None,
            hooked: false,
            shutdown_hook,
            live_restore_hook: None,
            live_restored: None,
            status_error_logged: false,
        }
    }

    #[must_use]
    pub fn from_managed_session_for_test(
        signals: mpsc::UnboundedReceiver<PatcherSignal>,
        hook: LiveRestoreHook,
    ) -> Self {
        Self::from_managed_session(signals, None, None)
            .with_live_restore(hook, Arc::new(AtomicBool::new(false)))
    }

    #[must_use]
    pub fn with_shutdown_for_test(mut self, hook: ShutdownHook) -> Self {
        self.shutdown_hook = Some(hook);
        self
    }

    #[must_use]
    pub(crate) fn with_live_restore(
        mut self,
        hook: LiveRestoreHook,
        live_restored: Arc<AtomicBool>,
    ) -> Self {
        self.live_restore_hook = Some(hook);
        self.live_restored = Some(live_restored);
        self
    }

    #[must_use]
    pub fn supports_live_restore(&self) -> bool {
        self.live_restore_hook.is_some()
    }

    pub fn take_live_restore(&mut self) -> Option<LiveRestoreHook> {
        self.live_restore_hook.take()
    }

    #[must_use]
    pub fn was_restored_live(&self) -> bool {
        self.live_restored
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::SeqCst))
    }

    #[cfg(feature = "ltk")]
    pub async fn spawn_ltk_standalone_host(
        host_exe: &Path,
        overlay_dir: &Path,
    ) -> Result<Self, InjectError> {
        ltk_host::spawn_ltk_standalone_host(host_exe, overlay_dir).await
    }

    pub async fn spawn_native_host(
        host_exe: &Path,
        overlay_dir: &Path,
        pipe_name: &str,
        target_pid: Option<u32>,
    ) -> Result<Self, InjectError> {
        native::spawn_native_host(host_exe, overlay_dir, pipe_name, target_pid, None).await
    }

    pub async fn spawn_native_game_host(
        host_exe: &Path,
        dll_path: &Path,
        overlay_dir: &Path,
        pipe_name: &str,
        window_title: &str,
        image_name: &str,
    ) -> Result<Self, InjectError> {
        native::spawn_native_host(
            host_exe,
            overlay_dir,
            pipe_name,
            None,
            Some(native::HookLaunch {
                dll_path,
                window_title,
                image_name,
            }),
        )
        .await
    }

    pub async fn wait_for(
        &mut self,
        wanted: PatcherSignal,
        timeout: Duration,
    ) -> Result<(), InjectError> {
        let unconfirmed = || InjectError::HookUnconfirmed {
            timeout_ms: timeout.as_millis() as u64,
        };
        if self.hooked {
            return Ok(());
        }
        let wait = async {
            loop {
                match self.signals.recv().await {
                    Some(PatcherSignal::Hooked) => {
                        self.hooked = true;
                        return Ok(());
                    }
                    Some(PatcherSignal::Failed) => return Err(InjectError::HookFailed),
                    Some(signal) if signal == wanted => return Ok(()),
                    Some(_) => {}
                    None => {
                        return Err(InjectError::Process(
                            "overlay process closed its output before signalling".into(),
                        ));
                    }
                }
            }
        };
        tokio::time::timeout(timeout, wait)
            .await
            .unwrap_or_else(|_| Err(unconfirmed()))
    }

    pub fn ready_for_next_game(&mut self) -> Result<(), i32> {
        if self.live_restored.is_some() && self.live_restore_hook.is_none() {
            return Err(0);
        }
        if let Some(code) = self.exited() {
            return Err(code);
        }
        self.hooked = false;
        while self.signals.try_recv().is_ok() {}
        Ok(())
    }

    pub fn exited(&mut self) -> Option<i32> {
        if let Some(child) = self.child.as_mut() {
            return match child.try_wait() {
                Ok(Some(status)) => Some(status.code().unwrap_or(-1)),
                Ok(None) => None,
                Err(e) => {
                    if std::mem::replace(&mut self.status_error_logged, true) {
                        debug!(pid = ?child.id(), error = %e, "The patcher's exit status could not be read");
                    } else {
                        warn!(pid = ?child.id(), error = %e, "The patcher's exit status could not be read");
                    }
                    None
                }
            };
        }
        self._stdout_reader
            .as_ref()
            .is_some_and(tokio::task::JoinHandle::is_finished)
            .then_some(0)
    }

    pub async fn exited_within(&mut self, grace: Duration) -> Option<i32> {
        let child = self.child.as_mut()?;
        match tokio::time::timeout(grace, child.wait()).await {
            Ok(Ok(status)) => Some(status.code().unwrap_or(-1)),
            Ok(Err(e)) => {
                warn!(pid = ?child.id(), error = %e, "The patcher's exit status could not be read");
                None
            }
            Err(_) => None,
        }
    }

    pub async fn shutdown(mut self) {
        let started = Instant::now();
        if self.child.is_none() {
            if let Some(h) = self._stdout_reader.take() {
                h.abort();
            }
            if let Some(h) = self._stderr_reader.take() {
                h.abort();
            }
        }
        if let Some(hook) = self.shutdown_hook.take() {
            hook().await;
        }
        drop(self._stdin.take());

        let stopped = match self.child.take() {
            Some(child) => Some(stop_child(child).await),
            None => None,
        };

        let drain_started = Instant::now();
        for (stream, reader) in [
            ("stdout", self._stdout_reader.take()),
            ("stderr", self._stderr_reader.take()),
        ] {
            let Some(reader) = reader else {
                continue;
            };
            let abort = reader.abort_handle();
            match tokio::time::timeout(READER_DRAIN, reader).await {
                Ok(Ok(())) => {}
                Ok(Err(e)) => warn!(stream, error = %e, "Patcher output reader failed"),
                Err(_) => {
                    abort.abort();
                    debug!(
                        stream,
                        "Patcher output still open after the patcher exited; reader stopped"
                    );
                }
            }
        }
        if let Some((pid, exit_code, killed)) = stopped {
            info!(
                pid = ?pid,
                exit_code = ?exit_code,
                killed,
                drain_ms = elapsed_ms(drain_started),
                elapsed_ms = elapsed_ms(started),
                "Overlay process stopped"
            );
        }
    }
}

pub(crate) fn elapsed_ms(since: Instant) -> u64 {
    u64::try_from(since.elapsed().as_millis()).unwrap_or(u64::MAX)
}

impl Drop for OverlayProcess {
    fn drop(&mut self) {
        if let Some(hook) = self.shutdown_hook.take() {
            let fut = hook();
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn(fut);
            }
        }
        drop(self._stdin.take());
        if let Some(child) = self.child.as_mut() {
            info!(pid = ?child.id(), "Overlay process dropped without shutdown; terminating it");
            if let Err(e) = child.start_kill() {
                debug!(error = %e, "Overlay process already gone at drop");
            }
        }
        if let Some(h) = self._stdout_reader.take() {
            h.abort();
        }
        if let Some(h) = self._stderr_reader.take() {
            h.abort();
        }
    }
}

#[cfg(feature = "ltk")]
pub mod eol;
mod io;
#[cfg(feature = "ltk")]
pub(crate) mod ltk_host;
pub(crate) mod native;

#[cfg(test)]
mod tests;
