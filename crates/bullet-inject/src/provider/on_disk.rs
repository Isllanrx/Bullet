use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use tokio::sync::mpsc;
use tracing::{info, warn};

use crate::{
    build::wadalign,
    error::InjectError,
    injector::overlay_process::{OverlayProcess, PatcherSignal, ShutdownHook},
    pipeline::PipelineConfig,
};

pub async fn spawn_on_disk(
    config: &PipelineConfig,
    _mods: &[String],
    _state_tx: Option<bullet_core::state::StateSender>,
) -> Result<OverlayProcess, InjectError> {
    let game_dir = config.overlay_config.game_dir.clone();
    let overlay_dir = config.overlay_config.overlay_dir.clone();
    let (signal_tx, signal_rx) = mpsc::unbounded_channel::<PatcherSignal>();
    let patch = tokio::task::spawn_blocking({
        let game_dir = game_dir.clone();
        move || {
            let entries = collect_overlay_entries(&overlay_dir)?;
            let cancel = AtomicBool::new(false);
            wadalign::build_patch(&game_dir, &entries, &cancel)
        }
    })
    .await
    .map_err(|e| InjectError::Process(format!("wadalign build task panicked: {e}")))?
    .map_err(|e| {
        warn!(err = %e, "on-disk patch build failed");
        e
    })?;
    if patch.is_empty() {
        warn!("on-disk patch is empty; no WAD host slots found for the requested mods");
    }
    let slot_count = patch.slot_count();
    let patch = Arc::new(patch);
    let patch_apply = Arc::clone(&patch);
    let applied = tokio::task::spawn_blocking({
        let game_dir = game_dir.clone();
        move || wadalign::apply(&game_dir, &patch_apply)
    })
    .await
    .map_err(|e| InjectError::Process(format!("wadalign apply task panicked: {e}")))?
    .map_err(|e| {
        warn!(err = %e, "on-disk apply failed");
        e
    })?;
    info!(
        slots = slot_count,
        written = applied,
        "on-disk patch applied"
    );
    let _ = signal_tx.send(PatcherSignal::Armed); // ignore-ok: unbounded channel; receiver lives in OverlayProcess returned below
    let _ = signal_tx.send(PatcherSignal::Hooked); // ignore-ok: same
    let shutdown_hook: ShutdownHook = Box::new(move || {
        Box::pin(async move {
            let result =
                tokio::task::spawn_blocking(move || wadalign::restore(&game_dir, &patch)).await;
            match result {
                Ok(Ok(n)) => info!(restored = n, "on-disk patch restored"),
                Ok(Err(e)) => warn!(
                    err = %e,
                    "on-disk restore failed; WAD files may need manual recovery"
                ),
                Err(e) => warn!(err = %e, "on-disk restore task panicked"),
            }
        })
    });
    Ok(OverlayProcess::from_managed_session(
        signal_rx,
        None,
        Some(shutdown_hook),
    ))
}

fn collect_overlay_entries(
    overlay_dir: &std::path::Path,
) -> Result<Vec<wadalign::WadAlignInput>, InjectError> {
    let mut wads = Vec::new();
    collect_wad_paths(overlay_dir, &mut wads)?;
    let mut entries = Vec::new();
    for path in wads {
        let wad = bullet_wad::WadFile::open(&path)
            .map_err(|e| InjectError::Overlay(format!("open {}: {e}", path.display())))?;
        let hashes: Vec<u64> = wad.entries().map(|(h, _)| h).collect();
        for path_hash in hashes {
            let data = wad
                .read(path_hash)
                .map_err(|e| {
                    InjectError::Overlay(format!(
                        "read {:016x} from {}: {e}",
                        path_hash,
                        path.display()
                    ))
                })?
                .ok_or_else(|| {
                    InjectError::Overlay(format!(
                        "entry {:016x} missing in {}",
                        path_hash,
                        path.display()
                    ))
                })?;
            entries.push(wadalign::WadAlignInput {
                path: String::new(),
                data,
                path_hash: Some(path_hash),
            });
        }
    }
    Ok(entries)
}

fn collect_wad_paths(
    dir: &std::path::Path,
    out: &mut Vec<std::path::PathBuf>,
) -> Result<(), InjectError> {
    let rd = match std::fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(InjectError::Io(e)),
    };
    for item in rd {
        let item = item.map_err(InjectError::Io)?;
        let file_type = item.file_type().map_err(InjectError::Io)?;
        let path = item.path();
        if file_type.is_dir() {
            collect_wad_paths(&path, out)?;
        } else if path.to_string_lossy().ends_with(".wad.client") {
            out.push(path);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::provider::{InjectionProvider, ProviderKind};

    #[test]
    fn on_disk_kind_roundtrip() {
        assert_eq!(InjectionProvider::OnDisk.kind(), ProviderKind::OnDisk);
        assert_eq!(
            InjectionProvider::from_kind(ProviderKind::OnDisk).kind(),
            ProviderKind::OnDisk
        );
    }

    #[test]
    fn on_disk_name() {
        assert_eq!(InjectionProvider::OnDisk.name(), "on-disk");
    }

    #[test]
    fn on_disk_capabilities() {
        let caps = InjectionProvider::OnDisk.capabilities();
        assert!(caps.builds_own_overlay);
        assert!(caps.live_match_supported);
    }

    #[test]
    fn collect_overlay_entries_missing_dir_returns_empty() {
        let result = super::collect_overlay_entries(std::path::Path::new(
            "/nonexistent/overlay/that/does/not/exist",
        ));
        assert!(result.is_ok());
        assert!(result.unwrap().is_empty());
    }
}
