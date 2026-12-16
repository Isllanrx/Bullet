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
