use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Once, PoisonError};

use tracing::{debug, warn};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemFacts {
    pub autostart: bool,
    pub tools_present: bool,
    pub game_found: bool,
    pub league_elevated: bool,
}

pub fn system_facts(tools: &[PathBuf], game_dir: &Path) -> SystemFacts {
    let autostart = match bullet_platform::autostart::is_enabled() {
        Ok(enabled) => enabled,
        Err(e) => {
            debug!(error = %e, "Start with Windows setting unreadable; shown as off");
            false
        }
    };
    let game_found = bullet_app::control_panel::game_found(game_dir);
    SystemFacts {
        autostart,
        tools_present: bullet_app::control_panel::tools_present(tools) || game_found,
        game_found,
        league_elevated: bullet_app::control_panel::league_process_elevated().is_some(),
    }
}

pub struct Cached<T> {
    value: Arc<Mutex<T>>,
    probing: Arc<AtomicBool>,
    probe: Arc<dyn Fn() -> T + Send + Sync>,
    changed: Arc<dyn Fn() + Send + Sync>,
}

struct Probing(Arc<AtomicBool>);

impl Drop for Probing {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

impl<T: Clone + PartialEq + Send + 'static> Cached<T> {
    pub fn new(
        probe: impl Fn() -> T + Send + Sync + 'static,
        changed: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        Self {
            value: Arc::new(Mutex::new(probe())),
            probing: Arc::default(),
            probe: Arc::new(probe),
            changed: Arc::new(changed),
        }
    }

    pub fn latest(&self) -> T {
        let current = self
            .value
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        self.refresh();
        current
    }

    fn refresh(&self) {
        if self.probing.swap(true, Ordering::SeqCst) {
            return;
        }
        let probing = Probing(Arc::clone(&self.probing));
        let value = Arc::clone(&self.value);
        let probe = Arc::clone(&self.probe);
        let changed = Arc::clone(&self.changed);
        let spawned = std::thread::Builder::new()
            .name("bullet-panel-facts".into())
            .spawn(move || {
                let _probing = probing;
                let fresh = probe();
                let differs = {
                    let mut value = value.lock().unwrap_or_else(PoisonError::into_inner);
                    let differs = *value != fresh;
                    *value = fresh;
                    differs
                };
                if differs {
                    changed();
                }
            });
        if let Err(e) = spawned {
            static REPORTED: Once = Once::new();
            REPORTED.call_once(|| {
                warn!(error = %e, "Control panel facts cannot be refreshed; the last ones are shown");
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicU32;
    use std::sync::mpsc::channel;
    use std::time::Duration;

    use super::*;

    #[test]
    fn the_last_value_is_returned_while_one_probe_runs_off_the_caller() {
        let calls = Arc::new(AtomicU32::new(0));
        let (release, held) = channel::<()>();
        let held = Mutex::new(held);
        let (changed, changes) = channel();
        let cached = Cached::new(
            {
                let calls = Arc::clone(&calls);
                move || {
                    let call = calls.fetch_add(1, Ordering::SeqCst);
                    if call > 0 {
                        held.lock()
                            .expect("gate")
                            .recv_timeout(Duration::from_secs(5))
                            .expect("released");
                    }
                    call
                }
            },
            move || changed.send(()).expect("test is listening"),
        );

        assert_eq!(cached.latest(), 0, "the primed value, without waiting");
        assert_eq!(cached.latest(), 0, "a slow probe never blocks the caller");
        release.send(()).expect("probe is waiting");
        changes
            .recv_timeout(Duration::from_secs(5))
            .expect("a new value is announced");
        assert_eq!(calls.load(Ordering::SeqCst), 2, "one probe at a time");
        assert_eq!(*cached.value.lock().expect("value"), 1);
    }
}
