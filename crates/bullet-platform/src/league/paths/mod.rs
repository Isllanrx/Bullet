use std::path::{Path, PathBuf};
use std::sync::Mutex;

use tracing::{debug, info, warn};

use crate::error::PlatformError;

pub use super::game_choice::{init_game_dir_choice, save_game_dir_choice};

pub fn install_dir() -> Result<PathBuf, PlatformError> {
    if let Ok(base) = std::env::var("PROGRAMFILES") {
        return Ok(PathBuf::from(base).join("Bullet"));
    }
    #[cfg(target_os = "macos")]
    {
        return Ok(PathBuf::from("/Applications/Bullet.app/Contents/MacOS"));
    }
    #[cfg(not(target_os = "macos"))]
    {
        Err(PlatformError::Path("PROGRAMFILES not set".into()))
    }
}

pub fn data_dir() -> Result<PathBuf, PlatformError> {
    Ok(crate::user_profile::local_app_data()?.join("Bullet"))
}

pub fn logs_dir() -> Result<PathBuf, PlatformError> {
    Ok(data_dir()?.join("logs"))
}

pub const STAR_GATE_FILE: &str = "star_gate.bin";

pub fn state_dir() -> Result<PathBuf, PlatformError> {
    Ok(data_dir()?.join("state"))
}

#[must_use]
pub fn tools_dir_candidates(data_dir: &Path) -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(override_dir) = std::env::var("BULLET_TOOLS_DIR") {
        let p = PathBuf::from(override_dir);
        if !p.as_os_str().is_empty() {
            candidates.push(p);
        }
    }
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
    {
        let beside = dir.join("tools");
        if !candidates.contains(&beside) {
            candidates.push(beside);
        }
    }
    if let Ok(install) = install_dir() {
        let p = install.join("tools");
        if !candidates.contains(&p) {
            candidates.push(p);
        }
    }
    candidates.push(data_dir.join("tools"));
    debug!(candidates = ?candidates, "Tools folder candidates");
    candidates
}

#[must_use]
pub fn riot_league_installs() -> Vec<PathBuf> {
    riot_installs(&mut Vec::new())
}

fn riot_metadata_dir(notes: &mut Vec<String>) -> Option<PathBuf> {
    if let Ok(program_data) = std::env::var("ProgramData") {
        return Some(
            PathBuf::from(program_data)
                .join("Riot Games")
                .join("Metadata"),
        );
    }
    #[cfg(target_os = "macos")]
    {
        let shared = PathBuf::from("/Users/Shared/Riot Games/Metadata");
        if shared.exists() {
            return Some(shared);
        }
    }
    notes.push("ProgramData is not set".into());
    None
}

#[cfg_attr(not(target_os = "macos"), allow(unused_variables, clippy::ptr_arg))]
fn append_macos_default_installs(installs: &mut Vec<PathBuf>) {
    #[cfg(target_os = "macos")]
    {
        let mut defaults = vec![
            PathBuf::from("/Applications/League of Legends.app/Contents/LoL"),
            PathBuf::from("/Applications/League of Legends.app"),
        ];
        if let Some(home) = std::env::home_dir() {
            defaults.push(home.join("Applications/League of Legends.app/Contents/LoL"));
            defaults.push(home.join("Applications/League of Legends.app"));
        }
        for candidate in defaults {
            if candidate.exists() && !installs.contains(&candidate) {
                installs.push(candidate);
            }
        }
    }
}

fn riot_installs(notes: &mut Vec<String>) -> Vec<PathBuf> {
    let mut installs = Vec::new();
    let Some(metadata) = riot_metadata_dir(notes) else {
        append_macos_default_installs(&mut installs);
        return installs;
    };
    let entries = match std::fs::read_dir(&metadata) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            notes.push(format!("no Riot metadata folder at {}", metadata.display()));
            append_macos_default_installs(&mut installs);
            return installs;
        }
        Err(e) => {
            notes.push(format!(
                "Riot metadata folder {} unreadable: {e}",
                metadata.display()
            ));
            append_macos_default_installs(&mut installs);
            return installs;
        }
    };
    let mut patchlines: Vec<String> = Vec::new();
    for entry in entries {
        match entry {
            Ok(entry) if entry.path().is_dir() => {
                if let Some(name) = entry.file_name().to_str().map(str::to_owned) {
                    patchlines.push(name);
                }
            }
            Ok(_) => {}
            Err(e) => notes.push(format!("Riot metadata entry unreadable: {e}")),
        }
    }
    patchlines.retain(|name| {
        ["league_of_legends.", "tft.", "teamfight_tactics."]
            .iter()
            .any(|prefix| {
                name.strip_prefix(prefix)
                    .is_some_and(|rest| !rest.is_empty() && !rest.contains('.'))
            })
    });

    patchlines.sort_by_key(|name| {
        let rank = match name.as_str() {
            "league_of_legends.live" => 0,
            "tft.live" | "teamfight_tactics.live" => 1,
            _ if name.starts_with("league_of_legends.") => 2,
            _ => 3,
        };
        (rank, name.clone())
    });

    for name in &patchlines {
        let settings = metadata
            .join(name)
            .join(format!("{name}.product_settings.yaml"));
        match std::fs::read_to_string(&settings) {
            Ok(text) => match install_path_from_settings(&text) {
                Some(path) => installs.push(path),
                None => notes.push(format!("{name} registers no install path")),
            },
            Err(e) => notes.push(format!("{} unreadable: {e}", settings.display())),
        }
    }
    append_macos_default_installs(&mut installs);
    installs
}

fn install_path_from_settings(text: &str) -> Option<PathBuf> {
    text.lines().find_map(|line| {
        let value = line.strip_prefix("product_install_full_path:")?.trim();
        let value = value.trim_matches('"').trim_matches('\'');
        (!value.is_empty()).then(|| PathBuf::from(value))
    })
}

#[must_use]
pub fn discover_game_dir() -> Option<PathBuf> {
    discover_game_dir_with_source().map(|(dir, _)| dir)
}

static LAST_OUTCOME: Mutex<String> = Mutex::new(String::new());

fn outcome_changed(outcome: String) -> bool {
    let mut last = LAST_OUTCOME.lock().unwrap_or_else(|e| e.into_inner());
    if *last == outcome {
        return false;
    }
    *last = outcome;
    true
}

fn remember_miss(summary: &str) {
    if outcome_changed(format!("miss:{summary}")) {
        warn!(reasons = summary, "League install not found");
    }
}

fn found(
    dir: PathBuf,
    source: &'static str,
    rejected: &[String],
) -> Option<(PathBuf, &'static str)> {
    if outcome_changed(format!("found:{source}:{}", dir.display())) {
        info!(dir = %dir.display(), source, rejected = rejected.len(), "League install discovered");
        if !rejected.is_empty() {
            debug!(
                reasons = rejected.join("; "),
                "League install candidates rejected"
            );
        }
    }
    Some((dir, source))
}

fn installed_game_dir(
    chosen: Option<PathBuf>,
    registered: Vec<PathBuf>,
    seen: Option<PathBuf>,
    notes: &mut Vec<String>,
) -> Option<(PathBuf, &'static str)> {
    if let Some(dir) = chosen.filter(|d| is_valid_game_dir(d)) {
        return Some((dir, "user_choice"));
    }
    for install in registered {
        match normalize_game_dir(&install) {
            Some(dir) => return Some((dir, "riot_client_installs")),
            None => notes.push(format!(
                "registered install {} is not a game install",
                install.display()
            )),
        }
    }
    seen.filter(|d| is_valid_game_dir(d))
        .map(|dir| (dir, "last_seen"))
}

fn game_dir_for(
    running: Option<PathBuf>,
    chosen: Option<PathBuf>,
    cached: &Path,
    discover: impl FnOnce() -> Option<PathBuf>,
) -> Option<PathBuf> {
    running
        .or_else(|| chosen.filter(|d| is_valid_game_dir(d)))
        .or_else(|| normalize_game_dir(cached))
        .or_else(discover)
}

fn running_install(notes: &mut Vec<String>) -> Option<(PathBuf, &'static str)> {
    for exe in crate::game_version::GAME_EXES
        .into_iter()
        .chain(crate::game_version::CLIENT_EXES)
    {
        match crate::process::ProcessFinder::find_process_path(exe) {
            Ok(Some(path)) => match path.parent().and_then(normalize_game_dir) {
                Some(valid) => {
                    super::game_choice::remember_seen_game_dir(&valid);
                    return Some((valid, exe));
                }
                None => notes.push(format!(
                    "{exe} runs from {}, which is not a game install",
                    path.display()
                )),
            },
            Ok(None) => {}
            Err(e) => notes.push(format!("{exe} lookup failed: {e}")),
        }
    }
    None
}

#[must_use]
pub fn current_game_dir(cached: &Path) -> Option<PathBuf> {
    let running = running_install(&mut Vec::new()).map(|(dir, _)| dir);
    game_dir_for(
        running,
        super::game_choice::chosen_game_dir(),
        cached,
        discover_game_dir,
    )
}

#[must_use]
pub fn discover_game_dir_with_source() -> Option<(PathBuf, &'static str)> {
    let mut notes = Vec::new();
    if let Some((dir, exe)) = running_install(&mut notes) {
        return found(dir, exe, &notes);
    }
    let registered = riot_installs(&mut notes);
    if let Some((dir, source)) = installed_game_dir(
        super::game_choice::chosen_game_dir(),
        registered,
        super::game_choice::seen_game_dir(),
        &mut notes,
    ) {
        return found(dir, source, &notes);
    }
    remember_miss(&notes.join("; "));
    None
}

pub fn is_valid_game_dir(path: &Path) -> bool {
    crate::game_version::game_exe(path).is_file() && path.join("DATA").is_dir()
}

pub fn normalize_game_dir(path: &Path) -> Option<PathBuf> {
    if is_valid_game_dir(path) {
        return Some(path.to_path_buf());
    }
    for candidate in [
        path.join("Game"),
        path.with_file_name("Game"),
        path.join("Contents/LoL/Game"),
        path.join("LoL/Game"),
    ] {
        if is_valid_game_dir(&candidate) {
            return Some(candidate);
        }
    }
    for ancestor in path.ancestors().skip(1).take(7) {
        if is_valid_game_dir(ancestor) {
            return Some(ancestor.to_path_buf());
        }
        for sub in ["Game", "Contents/LoL/Game"] {
            let candidate = ancestor.join(sub);
            if is_valid_game_dir(&candidate) {
                return Some(candidate);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests;
