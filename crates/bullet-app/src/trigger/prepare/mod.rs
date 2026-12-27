use super::*;

tokio::task_local! {
    static PREP: Prep;
    static STOP: std::sync::Arc<std::sync::atomic::AtomicBool>;
}

pub(super) fn stop_flag() -> std::sync::Arc<std::sync::atomic::AtomicBool> {
    STOP.try_with(std::sync::Arc::clone).unwrap_or_default()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Prep {
    Arm,
    Warm,
}

impl Prep {
    pub(super) fn current() -> Self {
        PREP.try_with(|prep| *prep).unwrap_or(Self::Arm)
    }

    pub(super) fn level(self, arm: tracing::Level) -> tracing::Level {
        match self {
            Self::Arm => arm,
            Self::Warm => tracing::Level::DEBUG,
        }
    }

    pub(super) fn staging(self) -> bullet_app::mods_store::Staging {
        match self {
            Self::Arm => bullet_app::mods_store::Staging::ForTheArm,
            Self::Warm => bullet_app::mods_store::Staging::InBackground,
        }
    }

    pub(super) async fn scope<F: std::future::Future>(self, work: F) -> F::Output {
        PREP.scope(self, work).await
    }

    pub(super) async fn stoppable<F: std::future::Future>(
        self,
        stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
        work: F,
    ) -> F::Output {
        STOP.scope(stop, self.scope(work)).await
    }
}

macro_rules! prep_event {
    ($arm:ident, $($rest:tt)+) => {{
        let level = super::Prep::current().level(tracing::Level::$arm);
        if level == tracing::Level::ERROR {
            tracing::error!($($rest)+);
        } else if level == tracing::Level::WARN {
            tracing::warn!($($rest)+);
        } else if level == tracing::Level::INFO {
            tracing::info!($($rest)+);
        } else {
            tracing::debug!($($rest)+);
        }
    }};
}

pub(super) mod compat;
pub(super) mod extract;
pub(super) mod mods;
pub(super) mod paths;
pub(super) mod skins;

fn library_wins(sync_repo: Option<std::ffi::OsString>) -> bool {
    sync_repo.is_some_and(|repo| !repo.is_empty())
}

impl InjectionTrigger {
    async fn library_package(&self, champ_id: u32, entry_id: u32) -> Option<PathBuf> {
        let library_root = self.paths.library_dir.clone();
        let scan = tokio::task::spawn_blocking(move || {
            bullet_core::library::scan_champion(&library_root, champ_id)
        })
        .await;
        match &scan {
            Ok(library) => library.package_for(entry_id).map(Path::to_path_buf),
            Err(e) => {
                warn!(error = %e, "Library scan task failed; falling back to path probing");
                None
            }
        }
        .or_else(|| {
            mods::find_skin_archive(
                std::slice::from_ref(&self.paths.library_dir),
                champ_id,
                entry_id,
            )
        })
    }
}

#[cfg(test)]
mod prep_tests {
    use super::*;
    use tracing::Level;

    #[tokio::test]
    async fn a_library_package_is_still_used_when_the_game_cannot_generate_the_skin() {
        let root = std::env::temp_dir().join(format!("bullet_pkg_fallback_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root); // ignore-ok: the fixture may not exist yet
        let data = root.join("Bullet");
        let mut paths = ResolvedPaths::discover_in(data.join("state"), data.clone());
        paths.library_dir = data.join("library");
        paths.mods_dir = data.join("mods");
        let champion = paths.library_dir.join("999999");
        std::fs::create_dir_all(&champion).expect("library");
        let file = std::fs::File::create(champion.join("999999001.fantome")).expect("archive");
        let mut writer = zip::ZipWriter::new(file);
        let options: zip::write::FileOptions<'_, '_, ()> = zip::write::FileOptions::default();
        writer
            .start_file("WAD/Bulletfixture.wad.client", options)
            .expect("wad");
        std::io::Write::write_all(&mut writer, b"RW\x03\x04").expect("wad body");
        writer.finish().expect("finish archive");
        let (tx, rx) = bullet_core::state::new_state_channel();
        let trigger = InjectionTrigger::new(tx, rx, paths);

        let prepared = trigger.prepare_package(999_999, 999_999_001, false).await;
        let _ = std::fs::remove_dir_all(&root); // ignore-ok: fixture cleanup

        assert_eq!(prepared, Some(vec!["999999_999999001".to_string()]));
    }

    #[test]
    fn the_name_is_left_out_when_the_game_is_about_to_start() {
        let now = std::time::Instant::now();
        let after = |seconds| Some(now + Duration::from_secs(seconds));
        assert!(mods::time_for_the_name(None, now));
        assert!(mods::time_for_the_name(after(6), now));
        assert!(!mods::time_for_the_name(after(3), now));
        assert!(!mods::time_for_the_name(
            Some(now),
            after(1).expect("later")
        ));
    }

    #[test]
    fn a_library_package_wins_only_when_the_user_asked_for_the_library_download() {
        assert!(!library_wins(None));
        assert!(!library_wins(Some("".into())));
        assert!(library_wins(Some("owner/repo".into())));
    }

    #[tokio::test]
    async fn a_warm_prepares_quietly_and_an_arm_keeps_its_levels() {
        assert_eq!(Prep::current(), Prep::Arm);
        assert_eq!(Prep::Arm.level(Level::INFO), Level::INFO);
        assert_eq!(Prep::Arm.level(Level::WARN), Level::WARN);
        let inside = Prep::Warm.scope(async { Prep::current() }).await;
        assert_eq!(inside, Prep::Warm);
        for level in [Level::ERROR, Level::WARN, Level::INFO] {
            assert_eq!(Prep::Warm.level(level), Level::DEBUG);
        }
        assert_eq!(Prep::current(), Prep::Arm);
    }
}
