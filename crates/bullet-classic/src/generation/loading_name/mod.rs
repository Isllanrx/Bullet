use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use tracing::{info, warn};

use crate::generator::StandardChampion;
use locale::read_table_cached;

mod locale;
mod records;
pub mod rst;

#[cfg(test)]
mod tests;

pub use locale::{client_locale, language_wad, strategy_for};
pub use records::{champion_aliases, form_record_table, ships_language_table};

pub const MOD_FOLDER: &str = "bullet_loading_name";

#[derive(Debug, Clone)]
pub struct LoadingNamePick {
    pub mod_folder: PathBuf,
    pub alias: Option<String>,
    pub skin_id: u32,
    pub parent_skin_id: Option<u32>,
    pub classic_slots: Vec<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Strategy {
    StringOverrides,
    LooseTable,
    Unsupported,
}

fn resolve_skin_display_name(
    game_dir: &Path,
    table: &[u8],
    alias: &str,
    skin_id: u32,
    parent_skin_id: Option<u32>,
) -> Option<String> {
    let skin_num = skin_id % 1000;
    let parent_num = parent_skin_id
        .map(|id| id % 1000)
        .filter(|&n| n != 0 && n != skin_num)
        .or_else(|| {
            StandardChampion::open(game_dir, alias)
                .ok()
                .and_then(|champ| champ.parent_skin(skin_num))
        });

    let mut candidates = Vec::with_capacity(2);
    if let Some(parent) = parent_num {
        candidates.push(parent);
    }
    if skin_num != 0 && !candidates.contains(&skin_num) {
        candidates.push(skin_num);
    }

    for num in candidates {
        for key in [
            format!("game_character_skin_displayname_{alias}_{num}"),
            format!("game_character_skin_displayname_Jade_{alias}_{num}"),
        ] {
            if let Some(name) = rst::read_text(table, rst::key_hash(&key))
                && !name.trim().is_empty()
            {
                return Some(name);
            }
        }
    }
    None
}

fn remove_dir_quiet(path: &Path) {
    if path.exists() {
        let _ = std::fs::remove_dir_all(path); // ignore-ok: best-effort cleanup of stale loading name mod
    }
}

pub fn build_loading_name_mod(
    game_dir: &Path,
    mods_dir: &Path,
    picks: &[LoadingNamePick],
    other_mods: &[PathBuf],
) -> Option<String> {
    let started = Instant::now();
    let final_dir = mods_dir.join(MOD_FOLDER);
    let active_picks: Vec<&LoadingNamePick> = picks
        .iter()
        .filter(|p| p.skin_id != 0 && p.skin_id % 1000 != 0)
        .collect();
    if active_picks.is_empty() {
        remove_dir_quiet(&final_dir);
        return None;
    }

    let strategy = strategy_for(game_dir);
    if strategy == Strategy::Unsupported {
        warn!(
            language_wads = records::language_wads(game_dir).len(),
            locale = ?client_locale(game_dir),
            "Game language archive not resolved; the loading screen keeps the champion name"
        );
        remove_dir_quiet(&final_dir);
        return None;
    }

    if strategy == Strategy::LooseTable
        && other_mods.iter().any(|other| ships_language_table(other))
    {
        info!(
            "Another active mod carries its own lol.stringtable; keeping champion name on loading screen"
        );
        remove_dir_quiet(&final_dir);
        return None;
    }

    let Some(wad_path) = language_wad(game_dir) else {
        warn!("Game language archive not resolved; the loading screen keeps the champion name");
        remove_dir_quiet(&final_dir);
        return None;
    };
    let stamp = records::loading_stamp(&wad_path, &active_picks);
    let rebuild = match std::fs::read_to_string(final_dir.join("META").join("stamp.txt")) {
        Ok(previous) if previous == stamp => {
            info!(
                elapsed_ms = started.elapsed().as_millis(),
                "Loading screen skin name mod reused unchanged"
            );
            return Some(MOD_FOLDER.to_owned());
        }
        Ok(_) => "stamp_changed",
        Err(_) => "no_stamp",
    };
    let (table, table_cached) = match read_table_cached(&wad_path) {
        Ok(table) => table,
        Err(e) => {
            warn!(wad = %wad_path.display(), error = %e, "Could not read lol.stringtable from language WAD");
            remove_dir_quiet(&final_dir);
            return None;
        }
    };

    let partial = mods_dir.join(format!("{MOD_FOLDER}.partial"));
    remove_dir_quiet(&partial);
    if let Err(e) = std::fs::create_dir_all(partial.join("META")) {
        warn!(folder = %partial.display(), error = %e, "Loading screen skin name mod folder not created");
        return None;
    }
    let (mut texts, mut descriptions, mut total_repointed) = (BTreeMap::new(), Vec::new(), 0usize);

    for pick in active_picks {
        let aliases = pick
            .alias
            .clone()
            .map_or_else(|| champion_aliases(&pick.mod_folder), |alias| vec![alias]);
        for alias in aliases {
            let Some(skin_display) = resolve_skin_display_name(
                game_dir,
                &table,
                &alias,
                pick.skin_id,
                pick.parent_skin_id,
            ) else {
                continue;
            };
            if !pick.classic_slots.is_empty() {
                let mut wrote = false;
                for &slot in &pick.classic_slots {
                    if slot != 0 {
                        texts.insert(
                            format!("game_character_skin_displayname_Jade_{alias}_{slot}"),
                            skin_display.clone(),
                        );
                        wrote = true;
                    }
                }
                if wrote {
                    descriptions.push(skin_display);
                    break;
                }
            }
            let champ_key = format!("{}{alias}", rst::RECORD_KEY_PREFIX);
            let Some(champ_display) = rst::read_text(&table, rst::key_hash(&champ_key)) else {
                continue;
            };

            let repointed =
                records::repoint_champion_records(game_dir, &pick.mod_folder, &alias, &partial);
            total_repointed += repointed;
            texts.insert(champ_key, skin_display.clone());
            if repointed > 0 {
                texts.insert(
                    format!("{}{alias}", rst::RECORD_KEY_OWN_PREFIX),
                    champ_display,
                );
            }
            descriptions.push(skin_display);
            break;
        }
    }

    if texts.is_empty() {
        info!(
            "No skin display name found in the string table; the loading screen keeps the champion name"
        );
        remove_dir_quiet(&partial);
        remove_dir_quiet(&final_dir);
        return None;
    }

    let description = descriptions.join(", ");
    let lang_wad_name = wad_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("Global.en_US.wad.client");
    let info_json = match strategy {
        Strategy::LooseTable | Strategy::StringOverrides => {
            let updates: Vec<(String, String)> =
                texts.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
            let Some(patched_table) = rst::with_texts_compact(&table, &updates)
                .or_else(|| rst::with_texts(&table, &updates))
            else {
                warn!(
                    names = updates.len(),
                    "lol.stringtable could not take the skin names; the loading screen keeps the champion name"
                );
                remove_dir_quiet(&partial);
                return None;
            };
            let table_dst = partial
                .join("WAD")
                .join(lang_wad_name)
                .join("data")
                .join("menu")
                .join("en_us")
                .join("lol.stringtable");
            let written = match table_dst.parent() {
                Some(parent) => std::fs::create_dir_all(parent),
                None => Ok(()),
            }
            .and_then(|()| std::fs::write(&table_dst, patched_table));
            if let Err(e) = written {
                warn!(path = %table_dst.display(), error = %e, "Loading screen string table not written");
                remove_dir_quiet(&partial);
                return None;
            }
            let locale = client_locale(game_dir)
                .unwrap_or_else(|| "en_us".to_owned())
                .to_ascii_lowercase();
            let mut root = serde_json::json!({
                "Author": "Bullet",
                "Description": description,
                "Name": "Loading screen name",
                "Version": "1.0.0"
            });
            if locale == "en_us" {
                root["Layers"] = serde_json::json!({
                    "base": {
                        "Name": "base",
                        "Priority": 0,
                        "StringOverrides": { "en_us": texts }
                    }
                });
            }
            root
        }
        Strategy::Unsupported => {
            remove_dir_quiet(&partial);
            return None;
        }
    };

    let written = serde_json::to_vec(&info_json)
        .map_err(std::io::Error::other)
        .and_then(|bytes| std::fs::write(partial.join("META").join("info.json"), bytes));
    if let Err(e) = written {
        warn!(error = %e, "Loading screen skin name mod info not written");
        remove_dir_quiet(&partial);
        return None;
    }
    let _ = std::fs::write(partial.join("META").join("stamp.txt"), &stamp); // ignore-ok: optional reuse stamp
    remove_dir_quiet(&final_dir);
    if let Err(e) = crate::generator::publish_folder(&partial, &final_dir) {
        warn!(error = %e, "Could not finalize loading screen skin name mod");
        remove_dir_quiet(&partial);
        return None;
    }
    info!(names = ?descriptions, strategy = ?strategy, repointed_records = total_repointed, rebuild, table_cached, elapsed_ms = started.elapsed().as_millis(), "Loading screen skin name mod built");
    Some(MOD_FOLDER.to_owned())
}
