use super::super::tests::{fantome, game, shared, temp};
use super::super::{ScanGuard, ScanSummary};
use super::*;

#[tokio::test]
async fn an_imported_mod_is_checked_and_repaired_without_a_restart() {
    let dir = temp("imported");
    let game_dir = game(&dir, &[shared(&[0, 1, 44])]);
    let root = dir.join("custom_mods");
    let source = dir.join("downloads").join("Zed.fantome");
    fantome(&source, &[shared(&[0, 1])]);
    let original = std::fs::read(&source).expect("read");
    let (state_tx, state) = bullet_core::state::new_state_channel();
    let notice = CustomModsNotice::default();
    let checks = ImportChecks {
        roots: vec![root.clone()],
        game_dir,
        state_dir: dir.join("state"),
        notice: notice.clone(),
        state,
    };
    let scan = ScanGuard::try_enter(&checks.state_dir).expect("free");
    let token = CancellationToken::new();
    let running = tokio::spawn(checks.run(token.clone()));

    let imported = crate::mods_store::import_archive(
        &root,
        bullet_core::mods::ModCategory::Skin,
        Some(238),
        &source,
    )
    .expect("import");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(notice.summary(), None, "another scan holds the folder");
    drop(scan);

    tokio::time::timeout(Duration::from_secs(60), async {
        while notice.summary().is_none() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the import is checked in this session");
    assert_eq!(
        notice.summary(),
        Some(ScanSummary {
            repaired: 1,
            refused: 0
        })
    );
    assert_ne!(std::fs::read(&imported).expect("read"), original);
    token.cancel();
    running.await.expect("the task ends with the program");
    drop(state_tx);
    let _ = std::fs::remove_dir_all(&dir); // ignore-ok: cleanup
}
