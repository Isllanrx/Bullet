use super::*;
use std::path::PathBuf;
use std::time::Duration;

#[cfg(windows)]
#[test]
fn folder_watch_detects_creation_ready_wake_and_timeout() {
    let dir = std::env::temp_dir().join(format!("bullet_watch_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir); // ignore-ok: test cleanup
    std::fs::create_dir_all(&dir).expect("mkdir");

    let watch = FolderWatch::new();
    assert_eq!(
        watch.wait(
            std::slice::from_ref(&dir),
            Duration::from_millis(50),
            || false
        ),
        Some(WatchOutcome::Timeout)
    );
    assert_eq!(
        watch.wait(std::slice::from_ref(&dir), Duration::from_secs(1), || true),
        Some(WatchOutcome::Ready)
    );

    let (armed_tx, armed_rx) = std::sync::mpsc::channel();
    let dir_write = dir.clone();
    let writer = std::thread::spawn(move || {
        let _ = armed_rx.recv(); // ignore-ok: wait until FolderWatch registers the directory handle
        std::fs::write(dir_write.join("lockfile"), b"LeagueClient:1:2:tok:https").expect("write");
    });
    let outcome = watch.wait(std::slice::from_ref(&dir), Duration::from_secs(2), || {
        let _ = armed_tx.send(()); // ignore-ok: signal writer once watch handles are armed
        false
    });
    writer.join().expect("join writer");
    assert_eq!(outcome, Some(WatchOutcome::Changed));

    let waker = watch.waker();
    let waker_thread = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(40));
        waker.wake();
    });
    let woken = watch.wait(std::slice::from_ref(&dir), Duration::from_secs(2), || false);
    waker_thread.join().expect("join waker");
    assert_eq!(woken, Some(WatchOutcome::Woken));
    assert_eq!(
        watch.wait(std::slice::from_ref(&dir), Duration::from_secs(2), || false),
        Some(WatchOutcome::Woken)
    );

    assert_eq!(
        watch.wait(
            &[PathBuf::from("nonexistent_bullet_watch_xyz")],
            Duration::from_millis(20),
            || false
        ),
        None
    );

    let _ = std::fs::remove_dir_all(&dir); // ignore-ok: test cleanup
}

#[cfg(windows)]
#[test]
fn an_unwatchable_folder_warns_once() {
    let folder = PathBuf::from(r"Z:\bullet_unwatchable_test_folder");
    assert!(windows::first_failure(&folder));
    assert!(!windows::first_failure(&folder));
}
