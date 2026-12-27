use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use tracing::{info, warn};

use crate::build::wadalign::{self, staging};
use crate::ltf;

pub const UNINSTALL_FLAG: &str = "--uninstall-cleanup";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UninstallCleanup {
    Clean,
    GameOpen,
    NotRestored,
    CopiesKept(Vec<PathBuf>),
}

impl UninstallCleanup {
    #[must_use]
    pub fn exit_code(&self) -> i32 {
        match self {
            Self::Clean => 0,
            Self::GameOpen => 2,
            Self::NotRestored => 3,
            Self::CopiesKept(_) => 4,
        }
    }
}

#[must_use]
pub fn uninstall_cleanup() -> UninstallCleanup {
    clean(game_may_be_running(), put_originals_back, copy_folders)
}

fn clean(
    game_running: bool,
    restore: impl FnOnce() -> bool,
    folders: impl FnOnce() -> BTreeSet<PathBuf>,
) -> UninstallCleanup {
    if game_running {
        warn!("Uninstall cleanup refused: the game is open; record and prepared copies kept");
        return UninstallCleanup::GameOpen;
    }
    if !restore() {
        warn!("Uninstall cleanup: originals not restored; record and prepared copies kept");
        return UninstallCleanup::NotRestored;
    }
    let kept: Vec<PathBuf> = folders()
        .into_iter()
        .filter(|folder| !remove_copies(folder))
        .collect();
    if kept.is_empty() {
        UninstallCleanup::Clean
    } else {
        UninstallCleanup::CopiesKept(kept)
    }
}

fn game_may_be_running() -> bool {
    match bullet_platform::process::ProcessFinder::find_any_process(
        &bullet_platform::game_version::GAME_EXES,
    ) {
        Ok(found) => found.is_some(),
        Err(e) => {
            warn!(error = %e, "Process listing failed; the game is treated as running");
            true
        }
    }
}

fn put_originals_back() -> bool {
    if ltf::sources::is_prepared() {
        let restored = ltf::sources::recover_pending();
        info!(restored, "Prepared game files put back before uninstall");
        if ltf::sources::is_prepared() {
            return false;
        }
    }
    match wadalign::restore_from_disk(Path::new("")) {
        Ok(restored) => {
            info!(restored, "Patched slots restored before uninstall");
            !wadalign::recovery_record_pending()
        }
        Err(e) => {
            warn!(error = %e, "Patched game files could not be restored before uninstall");
            false
        }
    }
}

fn copy_folders() -> BTreeSet<PathBuf> {
    #[cfg(windows)]
    let mut roots = bullet_platform::disk::fixed_drive_roots();
    #[cfg(not(windows))]
    let mut roots = Vec::new();
    roots.extend(bullet_platform::paths::discover_game_dir());
    roots
        .iter()
        .filter_map(|root| staging::staging_root(root))
        .collect()
}

fn remove_copies(folder: &Path) -> bool {
    if folder
        .symlink_metadata()
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    {
        return true;
    }
    if !staging::is_bullet_prepared_folder(folder) {
        warn!(folder = %folder.display(), "Folder kept: it does not carry Bullet's file index");
        return false;
    }
    match std::fs::remove_dir_all(folder) {
        Ok(()) => {
            info!(folder = %folder.display(), "Prepared game file copies removed");
            true
        }
        Err(e) => {
            warn!(folder = %folder.display(), error = %e, "Prepared game file copies not removed");
            false
        }
    }
}

#[cfg(test)]
mod uninstall_tests;
