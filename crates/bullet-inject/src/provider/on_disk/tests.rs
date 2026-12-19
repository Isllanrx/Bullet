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
fn no_mods_plans_no_entries_and_reads_no_overlay() {
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let result = super::collect_overlay_entries(
        std::path::Path::new("/nonexistent/game"),
        std::path::Path::new("/nonexistent/mods"),
        &[],
        &cancel,
    );
    assert!(result.is_err(), "a game folder without WADs is an error");
}

fn planned(path_hash: u64, kind: u8) -> crate::overlay_builder::OverlayEntry {
    crate::overlay_builder::OverlayEntry {
        wad_relpath: std::path::PathBuf::from("Champions\\Vayne.wad.client"),
        path_hash,
        path: None,
        data: vec![1, 2, 3, 4],
        kind,
        uncompressed_size: 4,
        checksum: 0x1234,
    }
}

#[test]
fn a_planned_entry_keeps_its_slot_facts_and_takes_the_path_its_hash_names() {
    let named = "data/characters/vayne/skins/skin0.bin";
    let hash = bullet_wad::hash::wad_path_hash(named);
    let known = std::collections::HashMap::from([(hash, named.to_owned())]);

    let out =
        super::to_align_inputs(vec![planned(hash, 3), planned(7, 0)], &known, 0).expect("convert");

    assert_eq!(out.len(), 2);
    assert_eq!(out[0].path, named);
    assert_eq!(out[0].path_hash, Some(hash));
    assert_eq!(out[0].compression, bullet_wad::CompressionType::Zstd);
    assert_eq!(out[0].uncompressed_size, 4);
    assert_eq!(out[0].checksum, 0x1234);
    assert_eq!(
        out[0].wad_relpath.as_deref(),
        Some(std::path::Path::new("Champions\\Vayne.wad.client"))
    );
    assert_eq!(out[1].path, "", "an entry no BIN names keeps no path");
}

#[test]
fn an_unknown_compression_type_is_an_error_not_a_silent_drop() {
    let known = std::collections::HashMap::new();
    assert!(super::to_align_inputs(vec![planned(9, 200)], &known, 0).is_err());
}

#[tokio::test]
async fn live_restored_overlay_forces_reconnect_to_rearm() {
    let flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag_hook = std::sync::Arc::clone(&flag);
    let (_tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let mut overlay =
        crate::injector::overlay_process::OverlayProcess::from_managed_session(rx, None, None)
            .with_live_restore(
                Box::new(move || {
                    Box::pin(async move {
                        flag_hook.store(true, std::sync::atomic::Ordering::SeqCst);
                        true
                    })
                }),
                flag,
            );
    assert!(overlay.supports_live_restore());
    assert!(overlay.ready_for_next_game().is_ok());

    let hook = overlay.take_live_restore().expect("hook");
    assert!(hook().await);
    assert!(overlay.was_restored_live());
    assert_eq!(overlay.ready_for_next_game(), Err(0));
}
