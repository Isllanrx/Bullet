use std::path::Path;
use std::time::{Duration, Instant};

use tracing::{debug, info, warn};

const PUBLISH_ATTEMPTS: u32 = 9;
const PUBLISH_FIRST_WAIT: Duration = Duration::from_millis(10);
const HELD_BY_ANOTHER_PROCESS: [i32; 2] = [5, 32];

pub(crate) fn publish_folder(partial: &Path, target: &Path) -> std::io::Result<()> {
    let started = Instant::now();
    let mut wait = PUBLISH_FIRST_WAIT;
    let mut attempt = 1;
    loop {
        match std::fs::rename(partial, target) {
            Ok(()) => {
                if attempt > 1 {
                    info!(folder = %target.display(), attempts = attempt, elapsed_ms = started.elapsed().as_millis(), "Generated folder put in place after another process let go of it");
                }
                return Ok(());
            }
            Err(e)
                if attempt < PUBLISH_ATTEMPTS
                    && e.raw_os_error()
                        .is_some_and(|code| HELD_BY_ANOTHER_PROCESS.contains(&code)) =>
            {
                debug!(folder = %target.display(), attempt, error = %e, "Generated folder held by another process; trying again");
                std::thread::sleep(wait);
                wait *= 2;
                attempt += 1;
            }
            Err(e) => {
                warn!(folder = %target.display(), attempts = attempt, elapsed_ms = started.elapsed().as_millis(), error = %e, "Generated folder could not be put in place");
                return Err(e);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_generated_folder_held_for_a_moment_is_still_put_in_place() {
        let root = std::env::temp_dir().join(format!("bullet_publish_{}", std::process::id()));
        let (partial, target) = (root.join("std_abc_1.partial"), root.join("std_abc_1"));
        std::fs::create_dir_all(&partial).expect("partial folder");
        let file = partial.join("skin0.bin");
        std::fs::write(&file, b"skin").expect("generated file");
        let scanner = std::fs::File::open(&file).expect("held file");
        let release = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(120));
            drop(scanner);
        });
        let published = publish_folder(&partial, &target);
        release.join().expect("scanner thread");
        let kept = std::fs::read(target.join("skin0.bin"));
        let _ = std::fs::remove_dir_all(&root); // ignore-ok: fixture cleanup
        published.expect("published");
        assert_eq!(kept.expect("generated file"), b"skin");
    }

    #[test]
    fn a_generated_folder_that_does_not_exist_fails_at_once() {
        let root = std::env::temp_dir().join(format!("bullet_publish_none_{}", std::process::id()));
        let started = Instant::now();
        let error = publish_folder(&root.join("none.partial"), &root.join("none"));
        assert_eq!(
            error.expect_err("nothing to publish").kind(),
            std::io::ErrorKind::NotFound
        );
        assert!(started.elapsed() < Duration::from_secs(1));
    }
}
