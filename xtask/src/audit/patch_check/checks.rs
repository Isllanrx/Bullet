use std::collections::BTreeMap;
use std::path::Path;

use bullet_classic::{
    clip_looks, fixed_looks, form_sound, loading_name, sound_bank, special_looks,
};
use bullet_wad::hash::wad_path_hash;
use bullet_wad::prop::parse_prop_file;
use bullet_wad::wad::WadFile;

use crate::audit::skin_audit::champion_aliases;

const KNOWN_BIN_VERSION: u32 = 3;
const SHOWN: usize = 5;

pub(super) struct Champion {
    alias: String,
    wad: Option<WadFile>,
}

pub(super) fn champions(game: &Path) -> Vec<Champion> {
    let dir = game.join("DATA").join("FINAL").join("Champions");
    champion_aliases(game, &[])
        .into_iter()
        .map(|alias| Champion {
            wad: WadFile::open(&dir.join(format!("{alias}.wad.client"))).ok(),
            alias,
        })
        .collect()
}

fn read(wad: &WadFile, path: &str) -> Result<Option<Vec<u8>>, String> {
    wad.read(wad_path_hash(&path.to_ascii_lowercase()))
        .map_err(|e| e.to_string())
}

fn skin_bin(alias: &str, skin: u32) -> String {
    format!("data/characters/{alias}/skins/skin{skin}.bin")
}

fn listed(items: &[String]) -> String {
    let more = items.len().saturating_sub(SHOWN);
    let head = items.iter().take(SHOWN).cloned().collect::<Vec<_>>();
    match more {
        0 => head.join(", "),
        _ => format!("{} and {more} more", head.join(", ")),
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Older {
    Fails,
    StillRead,
}

pub(super) fn only_known(
    known: u32,
    older: Older,
    found: &BTreeMap<u32, Vec<String>>,
    unreadable: &[String],
) -> Result<String, String> {
    let mut problems: Vec<String> = found
        .iter()
        .filter(|(version, _)| **version > known || (older == Older::Fails && **version < known))
        .map(|(version, names)| {
            format!(
                "found version {version}, Bullet knows {known} ({})",
                listed(names)
            )
        })
        .collect();
    if !unreadable.is_empty() {
        problems.push(format!("unreadable: {}", listed(unreadable)));
    }
    let read = found.get(&known).map_or(0, Vec::len);
    if problems.is_empty() && read == 0 {
        problems.push("nothing was read; the game no longer keeps it where Bullet looks".into());
    }
    if problems.is_empty() {
        let kept: usize = found.range(..known).map(|(_, names)| names.len()).sum();
        Ok(match kept {
            0 => format!("version {known} in {read} files"),
            _ => format!("version {known} in {read} files, {kept} older ones the game still ships"),
        })
    } else {
        Err(problems.join("; "))
    }
}

pub(super) fn bin_version(champions: &[Champion]) -> Result<String, String> {
    let mut found: BTreeMap<u32, Vec<String>> = BTreeMap::new();
    let mut unreadable = Vec::new();
    for champion in champions {
        let Some(wad) = &champion.wad else {
            unreadable.push(format!("{}.wad.client", champion.alias));
            continue;
        };
        let path = skin_bin(&champion.alias, 0);
        match read(wad, &path) {
            Ok(None) => {}
            Ok(Some(bytes)) => match parse_prop_file(&bytes) {
                Ok(bin) => found.entry(bin.version).or_default().push(path),
                Err(e) => unreadable.push(format!("{path}: {e}")),
            },
            Err(e) => unreadable.push(format!("{path}: {e}")),
        }
    }
    only_known(KNOWN_BIN_VERSION, Older::Fails, &found, &unreadable)
}

pub(super) fn bank_version(champions: &[Champion]) -> Result<String, String> {
    let mut found: BTreeMap<u32, Vec<String>> = BTreeMap::new();
    let mut unreadable = Vec::new();
    for champion in champions {
        let Some(wad) = &champion.wad else {
            continue;
        };
        let Ok(Some(skin)) = read(wad, &skin_bin(&champion.alias, 0)) else {
            continue;
        };
        let Ok(banks) = form_sound::bank_paths(&skin) else {
            continue;
        };
        for path in banks {
            let version = read(wad, &path).and_then(|bytes| match bytes {
                None => Ok(None),
                Some(bytes) => sound_bank::parse(&bytes)
                    .map(|bank| bank.version())
                    .map_err(|e| e.to_string()),
            });
            match version {
                Ok(Some(version)) => found.entry(version).or_default().push(path),
                Ok(None) => {}
                Err(e) => unreadable.push(format!("{path}: {e}")),
            }
        }
    }
    only_known(
        form_sound::KNOWN_VERSION,
        Older::StillRead,
        &found,
        &unreadable,
    )
}

pub(super) fn tabled_skins() -> Vec<(&'static str, u32)> {
    clip_looks::tabled_skins()
        .chain(special_looks::tabled_skins())
        .chain(fixed_looks::tabled_skins())
        .collect()
}

pub(super) fn tabled_records() -> Vec<(&'static str, &'static str)> {
    loading_name::form_record_table()
        .iter()
        .flat_map(|(alias, records)| records.iter().map(|record| (*alias, *record)))
        .collect()
}

pub(super) fn names(
    champions: &[Champion],
    skins: &[(&str, u32)],
    records: &[(&str, &str)],
) -> Result<String, String> {
    let wad_of = |alias: &str| {
        champions
            .iter()
            .find(|c| c.alias.eq_ignore_ascii_case(alias))
            .and_then(|c| c.wad.as_ref())
    };
    let holds = |wad: &WadFile, path: String| wad.contains(wad_path_hash(&path));
    let mut gone = Vec::new();
    for (alias, skin) in skins {
        let lower = alias.to_ascii_lowercase();
        match wad_of(alias) {
            None => gone.push(format!("champion {alias}")),
            Some(wad) if !holds(wad, skin_bin(&lower, *skin)) => {
                gone.push(format!("skin {alias} {skin}"));
            }
            Some(_) => {}
        }
    }
    for (alias, record) in records {
        match wad_of(alias) {
            None => gone.push(format!("champion {alias}")),
            Some(wad) if !holds(wad, format!("data/characters/{record}/{record}.bin")) => {
                gone.push(format!("record {record} of {alias}"));
            }
            Some(_) => {}
        }
    }
    gone.sort();
    gone.dedup();
    if gone.is_empty() {
        Ok(format!(
            "{} tabled skins and {} form records exist",
            skins.len(),
            records.len()
        ))
    } else {
        Err(format!(
            "tables in bullet-classic name what the game no longer has: {}",
            listed(&gone)
        ))
    }
}
