use std::path::{Path, PathBuf};
use std::sync::{PoisonError, RwLock};

use tracing::{info, warn};

use crate::error::PlatformError;

const CHOICE_FILE: &str = "game_dir.txt";
const SEEN_FILE: &str = "game_dir_seen.txt";

static CHOSEN: RwLock<Option<PathBuf>> = RwLock::new(None);
static SEEN: RwLock<Seen> = RwLock::new(Seen {
    state_dir: None,
    game_dir: None,
});

struct Seen {
    state_dir: Option<PathBuf>,
    game_dir: Option<PathBuf>,
}

pub fn init_game_dir_choice(state_dir: &Path) {
    *SEEN.write().unwrap_or_else(PoisonError::into_inner) = Seen {
        state_dir: Some(state_dir.to_path_buf()),
        game_dir: read_seen(state_dir),
    };
    let file = state_dir.join(CHOICE_FILE);
    let raw = match std::fs::read_to_string(&file) {
        Ok(raw) => raw,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
        Err(e) => {
            warn!(error = %e, file = %file.display(), "Could not read the game folder chosen by the user");
            return;
        }
    };
    let saved = PathBuf::from(raw.trim());
    match super::paths::normalize_game_dir(&saved) {
        Some(dir) => {
            info!(game = %dir.display(), "Game folder chosen by the user loaded");
            store(dir);
        }
        None => warn!(
            path = %saved.display(),
            "The game folder chosen by the user is no longer a League install; ignoring it"
        ),
    }
}

pub fn save_game_dir_choice(state_dir: &Path, picked: &Path) -> Result<PathBuf, PlatformError> {
    let dir = super::paths::normalize_game_dir(picked).ok_or_else(|| {
        PlatformError::Path(format!(
            "{} is not a League of Legends install",
            picked.display()
        ))
    })?;
    crate::fs::atomic_write(
        &state_dir.join(CHOICE_FILE),
        dir.to_string_lossy().as_bytes(),
        true,
    )?;
    info!(game = %dir.display(), "Game folder chosen by the user");
    store(dir.clone());
    Ok(dir)
}

pub(crate) fn chosen_game_dir() -> Option<PathBuf> {
    CHOSEN
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

fn store(dir: PathBuf) {
    *CHOSEN.write().unwrap_or_else(PoisonError::into_inner) = Some(dir);
}

pub(crate) fn seen_game_dir() -> Option<PathBuf> {
    SEEN.read()
        .unwrap_or_else(PoisonError::into_inner)
        .game_dir
        .clone()
}

pub(crate) fn remember_seen_game_dir(dir: &Path) {
    if seen_game_dir().as_deref() == Some(dir) {
        return;
    }
    let state_dir = {
        let mut seen = SEEN.write().unwrap_or_else(PoisonError::into_inner);
        if seen.game_dir.as_deref() == Some(dir) {
            return;
        }
        seen.game_dir = Some(dir.to_path_buf());
        seen.state_dir.clone()
    };
    if let Some(state_dir) = state_dir {
        write_seen(&state_dir, dir);
    }
}

fn read_seen(state_dir: &Path) -> Option<PathBuf> {
    let file = state_dir.join(SEEN_FILE);
    let raw = match std::fs::read_to_string(&file) {
        Ok(raw) => raw,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        Err(e) => {
            warn!(error = %e, file = %file.display(), "Could not read the game folder remembered from the last run");
            return None;
        }
    };
    let saved = PathBuf::from(raw.trim());
    let dir = super::paths::normalize_game_dir(&saved);
    if dir.is_none() {
        info!(
            path = %saved.display(),
            "The game folder remembered from the last run is no longer a League install; ignoring it"
        );
    }
    dir
}

fn write_seen(state_dir: &Path, dir: &Path) {
    match crate::fs::atomic_write(
        &state_dir.join(SEEN_FILE),
        dir.to_string_lossy().as_bytes(),
        true,
    ) {
        Ok(()) => info!(
            game = %dir.display(),
            "Game folder seen running and remembered; the next start prepares the game files from it"
        ),
        Err(e) => warn!(
            error = %e,
            game = %dir.display(),
            "The game folder seen running was not saved; the next start looks for it again"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_install(root: &Path) -> PathBuf {
        let game = root
            .join("Riot Games")
            .join("League of Legends")
            .join("Game");
        std::fs::create_dir_all(game.join("DATA").join("FINAL")).expect("data folder");
        let exe = crate::game_version::game_exe(&game);
        std::fs::write(&exe, b"").expect("game exe");
        game
    }

    #[test]
    fn picking_data_final_saves_the_game_folder_and_survives_a_restart() {
        let root = std::env::temp_dir().join(format!("bullet_game_choice_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root); // ignore-ok: test temp dir reset
        let game = fake_install(&root);
        let state = root.join("state");
        std::fs::create_dir_all(&state).expect("state folder");

        let saved = save_game_dir_choice(&state, &game.join("DATA").join("FINAL")).expect("saved");
        assert_eq!(saved, game);
        assert_eq!(chosen_game_dir(), Some(game.clone()));

        *CHOSEN.write().unwrap_or_else(PoisonError::into_inner) = None;
        init_game_dir_choice(&state);
        assert_eq!(chosen_game_dir(), Some(game));

        let _ = std::fs::remove_dir_all(&root); // ignore-ok: test temp dir teardown
    }

    #[test]
    fn a_game_folder_seen_running_is_found_again_after_a_restart() {
        let root = std::env::temp_dir().join(format!("bullet_game_seen_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root); // ignore-ok: test temp dir reset
        let game = fake_install(&root);
        let state = root.join("state");
        std::fs::create_dir_all(&state).expect("state folder");

        assert_eq!(read_seen(&state), None);
        write_seen(&state, &game);
        assert_eq!(read_seen(&state), Some(game.clone()));

        std::fs::remove_dir_all(&game).expect("game folder removed");
        assert_eq!(read_seen(&state), None);

        let _ = std::fs::remove_dir_all(&root); // ignore-ok: test temp dir teardown
    }

    #[test]
    fn a_folder_without_the_game_is_refused_and_nothing_is_saved() {
        let root = std::env::temp_dir().join(format!("bullet_game_refused_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root); // ignore-ok: test temp dir reset
        std::fs::create_dir_all(&root).expect("root");

        assert!(save_game_dir_choice(&root, &root).is_err());
        assert!(!root.join(CHOICE_FILE).exists());

        let _ = std::fs::remove_dir_all(&root); // ignore-ok: test temp dir teardown
    }
}
