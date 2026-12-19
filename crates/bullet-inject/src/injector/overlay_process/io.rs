use std::time::{Duration, Instant};

use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::process::Child;
use tokio::sync::mpsc;
use tracing::{debug, info, warn};

use super::{PatcherSignal, elapsed_ms};

pub(super) async fn stop_child(mut child: Child) -> (Option<u32>, Option<i32>, bool) {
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
