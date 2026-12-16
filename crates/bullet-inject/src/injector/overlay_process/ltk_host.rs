use std::path::Path;
use std::process::Stdio;

use tokio::io::AsyncWriteExt;
use tokio::process::{Child, Command};
use tokio::sync::mpsc;
use tracing::{info, warn};

use super::eol::HOST_LOCK_CODE;
use super::{HostOutput, OverlayProcess, PatcherSignal, read_host_output};
use crate::error::InjectError;

const LTK_LOG_LEVEL: u32 = 16;
const LTK_OPT_OUT_AH_V1: u32 = 4;

pub(crate) fn format_overlay_prefix(overlay_dir: &Path) -> String {
    let raw = overlay_dir.display().to_string();
    let trimmed = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    if trimmed.ends_with('\\') || trimmed.ends_with('/') {
        trimmed.to_string()
    } else {
        format!("{trimmed}\\")
    }
}

pub(crate) fn build_stdin_commands(overlay_dir: &Path) -> String {
    let prefix = format_overlay_prefix(overlay_dir);
    format!(
        "config loglevel {LTK_LOG_LEVEL}\nconfig flags {LTK_OPT_OUT_AH_V1}\nconfig prefix {prefix}\nstart scan\n"
    )
}

pub(crate) fn parse_ltk_host_signal(line: &str) -> Option<PatcherSignal> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("host verification failed")
        || trimmed.contains(HOST_LOCK_CODE)
        || lower.contains("refusing_overlay")
        || lower.contains("end of life")
        || lower.contains("setwindowshookex failed")
        || lower.contains("status ") && lower.contains(" failed")
        || lower.contains("fatal")
        || lower.contains("error:")
    {
        return Some(PatcherSignal::Failed);
    }
    if lower.contains("hooked")
        || lower.contains("dll attached")
        || lower.contains("dll init done")
        || lower.contains("patcher attached")
        || lower.contains("redirected")
    {
        return Some(PatcherSignal::Hooked);
    }
    if lower.contains("scanning")
        || lower.contains("waiting for league")
        || lower.contains("status 0.") && lower.contains("scan")
        || lower.contains("armed")
    {
        return Some(PatcherSignal::Armed);
    }
    None
}

fn ltk_signal_logged(line: &str) -> Option<PatcherSignal> {
    let signal = parse_ltk_host_signal(line);
    if signal == Some(PatcherSignal::Failed) {
        warn!(line, "LTK standalone host reported failure");
    }
    signal
}

async fn abandon_child(mut child: Child, pid: Option<u32>, error: &str) {
    let killed = child.kill().await;
    warn!(
        pid = ?pid,
        error,
        killed = killed.is_ok(),
        "LTK standalone host could not be configured; terminated it"
    );
}

pub(super) async fn spawn_ltk_standalone_host(
    host_exe: &Path,
    overlay_dir: &Path,
) -> Result<OverlayProcess, InjectError> {
    let program_str = host_exe.display().to_string();
    if !host_exe.is_file() {
        return Err(InjectError::Process(format!(
            "LTK standalone host not found at '{program_str}'"
        )));
    }

    let mut cmd = Command::new(host_exe);
    cmd.stdin(Stdio::piped());
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::piped());
    cmd.kill_on_drop(true);
    if let Some(dir) = host_exe.parent() {
        cmd.current_dir(dir);
    }
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let mut child = cmd.spawn().map_err(|e| {
        InjectError::Process(format!(
            "failed to spawn LTK standalone host '{program_str}': {e}"
        ))
    })?;
    let spawned = std::time::Instant::now();
    let pid = child.id();

    let Some(mut stdin) = child.stdin.take() else {
        abandon_child(child, pid, "stdin unavailable").await;
        return Err(InjectError::Process(
            "LTK standalone host stdin unavailable".into(),
        ));
    };
    let commands = build_stdin_commands(overlay_dir);
    let written = match stdin.write_all(commands.as_bytes()).await {
        Ok(()) => stdin.flush().await,
        Err(e) => Err(e),
    };
    if let Err(e) = written {
        abandon_child(child, pid, &e.to_string()).await;
        return Err(InjectError::Process(format!(
            "failed writing commands to LTK standalone host: {e}"
        )));
    }
    info!(
        pid = ?pid,
        host = %program_str,
        overlay = %overlay_dir.display(),
        commands = %commands.trim_end().replace('\n', "; "),
        "LTK standalone host spawned"
    );

    let (tx, rx) = mpsc::unbounded_channel();
    let output = |stream| HostOutput {
        host: "ltk",
        stream,
        spawned,
        classify: ltk_signal_logged,
    };
    let stdout_reader = child
        .stdout
        .take()
        .map(|out| read_host_output(output("stdout"), out, tx.clone()));
    let stderr_reader = child
        .stderr
        .take()
        .map(|err| read_host_output(output("stderr"), err, tx));

    Ok(OverlayProcess::from_subprocess(
        child,
        Some(stdin),
        rx,
        stdout_reader,
        stderr_reader,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stdin_commands_follow_rose_ltk_protocol() {
        let cmds = build_stdin_commands(Path::new(r"\\?\D:\overlay"));
        assert!(cmds.contains("config loglevel 16\n"));
        assert!(cmds.contains("config flags 4\n"));
        assert!(cmds.contains("config prefix D:\\overlay\\\n"));
        assert!(cmds.ends_with("start scan\n"));
    }

    #[test]
    fn parser_maps_scan_hook_and_host_refusal() {
        assert_eq!(
            parse_ltk_host_signal("info: scanning for League of Legends"),
            Some(PatcherSignal::Armed)
        );
        assert_eq!(
            parse_ltk_host_signal("info: dll attached pid=1234"),
            Some(PatcherSignal::Hooked)
        );
        assert_eq!(
            parse_ltk_host_signal("ERROR host verification failed [VRF00000008]"),
            Some(PatcherSignal::Failed)
        );
        assert_eq!(
            parse_ltk_host_signal("status 0.02 failed SetWindowsHookEx failed: 0x00000000"),
            Some(PatcherSignal::Failed)
        );
    }

    #[tokio::test]
    async fn standalone_host_subprocess_receives_protocol_and_signals() {
        let dir = std::env::temp_dir().join(format!(
            "bullet_ltk_host_test_{}_{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir); // ignore-ok: clear previous test fixture
        let overlay = dir.join("overlay");
        std::fs::create_dir_all(&overlay).expect("mkdir");
        let script = dir.join("fake_ltk_host.cmd");
        std::fs::write(
            &script,
            "@echo off\r\n\
             echo info: scanning for League of Legends\r\n\
             echo info: dll attached pid=4242\r\n\
             ping -n 3 127.0.0.1 >nul\r\n",
        )
        .expect("write script");

        let mut proc = spawn_ltk_standalone_host(&script, &overlay)
            .await
            .expect("spawn fake ltk host");
        proc.wait_for(PatcherSignal::Armed, std::time::Duration::from_secs(5))
            .await
            .expect("armed");
        proc.wait_for(PatcherSignal::Hooked, std::time::Duration::from_secs(5))
            .await
            .expect("hooked");
        proc.shutdown().await;

        let _ = std::fs::remove_dir_all(&dir); // ignore-ok: cleanup test fixture
    }
}
