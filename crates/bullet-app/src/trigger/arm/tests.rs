use std::sync::{Arc, Mutex};

use super::*;

#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0
            .lock()
            .map_err(|_| std::io::Error::other("log buffer poisoned"))?
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test(flavor = "current_thread")]
async fn test_an_arm_samples_resources_when_it_ends_not_when_it_starts() {
    let logs = Captured::default();
    let writer = logs.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || writer.clone())
        .with_ansi(false)
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);

    let root = std::env::temp_dir().join(format!("bullet_arm_sample_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root); // ignore-ok: the fixture may not exist yet
    let data = root.join("Bullet");
    let paths = ResolvedPaths::discover_in(data.join("state"), data.clone());
    let (tx, rx) = bullet_core::state::new_state_channel();
    let trigger = InjectionTrigger::new(tx, rx, paths);
    let request = ArmRequest {
        key: ArmKey {
            champ_id: 157,
            entry_id: None,
            mods: 0,
            classic_slot: None,
            party: 0,
            second: None,
            lobby: false,
            tft: 0,
        },
        due: tokio::time::Instant::now(),
    };

    let armed = trigger.arm_patcher(request, HashSet::new()).await;
    let _ = std::fs::remove_dir_all(&root); // ignore-ok: fixture cleanup

    assert!(armed.is_none(), "nothing to build arms nothing");
    let text = String::from_utf8_lossy(&logs.0.lock().expect("log buffer")).into_owned();
    assert!(text.contains("at=\"arm_end\""), "{text}");
    assert!(!text.contains("at=\"arm_start\""), "{text}");
}

fn overlay_held_until(
    release: &std::sync::Arc<tokio::sync::Notify>,
) -> bullet_inject::overlay_process::OverlayProcess {
    let (_signal_tx, signals) = tokio::sync::mpsc::unbounded_channel();
    let release = std::sync::Arc::clone(release);
    bullet_inject::overlay_process::OverlayProcess::from_managed_session_for_test(
        signals,
        Box::new(|| Box::pin(async { true })),
    )
    .with_shutdown_for_test(Box::new(move || {
        Box::pin(async move { release.notified().await })
    }))
}

fn key_for(champ_id: u32) -> ArmKey {
    ArmKey {
        champ_id,
        entry_id: None,
        mods: 0,
        classic_slot: None,
        party: 0,
        second: None,
        lobby: false,
        tft: 0,
    }
}

fn armed_for(champ_id: u32, release: &std::sync::Arc<tokio::sync::Notify>) -> ArmedPatcher {
    ArmedPatcher {
        overlay: overlay_held_until(release),
        key: key_for(champ_id),
        armed_before_game: true,
        lcu_skin: None,
        arm_id: 1,
        armed_at: std::time::Instant::now(),
    }
}

fn idle_trigger() -> InjectionTrigger {
    let data = std::env::temp_dir().join(format!("bullet_cleanup_{}", std::process::id()));
    let paths = ResolvedPaths::discover_in(data.join("state"), data);
    let (tx, rx) = bullet_core::state::new_state_channel();
    InjectionTrigger::new(tx, rx, paths)
}

#[tokio::test]
async fn a_discarded_overlay_is_cleaned_up_aside_and_the_next_arm_waits_for_it() {
    let trigger = idle_trigger();
    let release = std::sync::Arc::new(tokio::sync::Notify::new());
    let state = bullet_core::state::AppState::default();
    let exclude = HashSet::new();
    let token = CancellationToken::new();

    let started = tokio::time::timeout(
        Duration::from_secs(5),
        trigger.handle_game_start(&state, Some(armed_for(157, &release)), &exclude, &token),
    )
    .await;
    assert!(started.is_ok_and(|overlay| overlay.is_none()));
    assert!(trigger.cleanups.pending());

    let request = ArmRequest {
        key: key_for(238),
        due: tokio::time::Instant::now(),
    };
    let next = trigger.arm_patcher(request, HashSet::new());
    tokio::pin!(next);
    let early = tokio::time::timeout(Duration::from_millis(200), &mut next).await;
    assert!(early.is_err(), "armed before the earlier clean-up finished");

    release.notify_one();
    let done = tokio::time::timeout(Duration::from_secs(5), next).await;
    assert!(done.is_ok());
    assert!(!trigger.cleanups.pending());
}

#[tokio::test]
async fn a_late_build_gives_up_when_the_running_game_holds_the_earlier_overlay() {
    let mut trigger = idle_trigger();
    trigger.cleanups.game_running = || true;
    let release = std::sync::Arc::new(tokio::sync::Notify::new());
    let stale = armed_for(157, &release);
    let key = stale.key;
    trigger.cleanups.start(None, Some(stale), "test");

    let late = tokio::time::timeout(
        Duration::from_secs(10),
        trigger.inject_late(
            key,
            &HashSet::new(),
            tokio::time::Instant::now(),
            &CancellationToken::new(),
        ),
    )
    .await;

    assert!(late.is_ok_and(|overlay| overlay.is_none()));
    assert!(matches!(
        trigger.state_rx.borrow().injection,
        InjectionStatus::Failed { .. }
    ));
    release.notify_one();
    trigger.cleanups.idle().await;
}

#[tokio::test]
async fn a_reconnect_after_the_restore_started_drops_the_overlay_and_queues_its_cleanup() {
    let trigger = idle_trigger();
    let release = std::sync::Arc::new(tokio::sync::Notify::new());
    let mut running = overlay_held_until(&release);
    let restore = running.take_live_restore();
    assert!(restore.is_some());
    let wanted = super::super::arm_key::WantedSkin::Skin(key_for(157));

    let (armed, kept) =
        super::super::session::resume_for_reconnect(Some(running), wanted, 1, &trigger.cleanups);

    assert!(armed.is_none() && kept.is_none());
    assert!(trigger.cleanups.pending());
    release.notify_one();
    trigger.cleanups.idle().await;
}
