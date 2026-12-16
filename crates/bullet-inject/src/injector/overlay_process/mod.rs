use std::path::Path;
use std::time::{Duration, Instant};

use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::process::{Child, ChildStdin};
use tokio::sync::mpsc;
use tracing::{debug, info, warn};

use crate::error::InjectError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatcherSignal {
    Armed,
    Hooked,
    Failed,
}

pub(crate) type ShutdownHook = Box<
    dyn FnOnce() -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>>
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
            status_error_logged: false,
        }
    }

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

async fn stop_child(mut child: Child) -> (Option<u32>, Option<i32>, bool) {
    let pid = child.id();
    match tokio::time::timeout(Duration::from_millis(150), child.wait()).await {
        Ok(Ok(status)) => (pid, status.code(), false),
        first => {
            if let Ok(Err(e)) = first {
                debug!(pid = ?pid, error = %e, "Overlay process status unreadable on stdin close; terminating it");
            }
            match child.kill().await {
                Ok(()) => match child.wait().await {
                    Ok(status) => (pid, status.code(), true),
                    Err(e) => {
                        warn!(pid = ?pid, error = %e, "Overlay process killed; its exit status could not be read");
                        (pid, None, true)
                    }
                },
                Err(e) => {
                    warn!(pid = ?pid, error = %e, "Failed to terminate overlay process");
                    (pid, None, false)
                }
            }
        }
    }
}

pub(crate) fn elapsed_ms(since: Instant) -> u64 {
    u64::try_from(since.elapsed().as_millis()).unwrap_or(u64::MAX)
}

pub(crate) struct HostOutput {
    pub(crate) host: &'static str,
    pub(crate) stream: &'static str,
    pub(crate) spawned: Instant,
    pub(crate) classify: fn(&str) -> Option<PatcherSignal>,
}

pub(crate) fn read_host_output<R>(
    output: HostOutput,
    source: R,
    tx: mpsc::UnboundedSender<PatcherSignal>,
) -> tokio::task::JoinHandle<()>
where
    R: AsyncRead + Unpin + Send + 'static,
{
    let HostOutput {
        host,
        stream,
        spawned,
        classify,
    } = output;
    tokio::spawn(async move {
        let mut reader = BufReader::new(source);
        let mut line = String::new();
        let mut lines = 0u64;
        let mut last_signal = None;
        let failure = loop {
            line.clear();
            match reader.read_line(&mut line).await {
                Ok(0) => break None,
                Ok(_) => {}
                Err(e) => break Some(e),
            }
            lines += 1;
            let trimmed = line.trim();
            let signal = classify(trimmed);
            if signal != Some(PatcherSignal::Failed) {
                debug!(host, stream, line = trimmed, "Patcher output");
            }
            let Some(signal) = signal else {
                continue;
            };
            if signal != PatcherSignal::Failed && last_signal != Some(signal) {
                info!(host, stream, signal = ?signal, since_spawn_ms = elapsed_ms(spawned), "Patcher state changed");
            }
            last_signal = Some(signal);
            let _ = tx.send(signal); // ignore-ok: the receiver is gone once the overlay process is dropped
        };
        match failure {
            None => info!(host, stream, lines, last_signal = ?last_signal, "Patcher output closed"),
            Some(e) => {
                warn!(host, stream, lines, last_signal = ?last_signal, error = %e, "Patcher output unreadable; reader stopped")
            }
        }
    })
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

pub mod eol;
pub(crate) mod ltk_host;
pub(crate) mod native;

#[cfg(test)]
mod tests;
