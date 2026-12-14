use crate::build::wadalign::host_index::{HostIndex, HostSlot};
use bullet_wad::CompressionType;
use bullet_wad::hash::wad_path_hash;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BankKind {
    Events,
    Audio,
    Other,
}

#[must_use]
pub fn bank_kind(path: &str) -> BankKind {
    let lower = path.to_ascii_lowercase();
    if lower.ends_with("_events.bnk") {
        BankKind::Events
    } else if lower.ends_with("_audio.bnk") {
        BankKind::Audio
    } else {
        BankKind::Other
    }
}

#[must_use]
pub fn is_bank_path(path: &str) -> bool {
    path.to_ascii_lowercase().ends_with(".bnk")
}

#[derive(Debug, Clone)]
pub struct BankDonor {
    pub wad_path: PathBuf,
    pub path_hash: u64,
    pub path: String,
    pub data_offset: u64,
    pub spec: bullet_wad::align::SlotSpec,
    pub kind: BankKind,
    pub tier: u8,
}

pub const MAP11_EVENTS_DONORS: [&str; 3] = [
    "assets/sounds/wwise2016/sfx/shared/mode_ruby_global_sfx_events.bnk",
    "assets/sounds/wwise2016/sfx/shared/items_sightward_skin09_events.bnk",
    "assets/sounds/wwise2016/sfx/shared/env_map11_bloom2025_events.bnk",
];

pub const MAP12_EVENTS_DONORS: [&str; 5] = [
    "assets/sounds/wwise2016/sfx/shared/mode_jade_sfx_events.bnk",
    "assets/sounds/wwise2016/sfx/shared/mode_slime2018_sfx_events.bnk",
    "assets/sounds/wwise2016/sfx/shared/items_sightward_skin09_events.bnk",
    "assets/sounds/wwise2016/sfx/shared/env_map11_bloom2025_events.bnk",
    "assets/sounds/wwise2016/sfx/shared/env_map14_sfx_events.bnk",
];

fn add_donor(
    out: &mut Vec<BankDonor>,
    seen: &mut HashSet<(PathBuf, u64)>,
    slot: &HostSlot,
    path: String,
    tier: u8,
) {
    if slot.shared || !matches!(slot.spec.kind, CompressionType::Zstd | CompressionType::Raw) {
        return;
    }
    let key = (slot.wad_path.clone(), slot.data_offset);
    if !seen.insert(key) {
        return;
    }
    let kind = bank_kind(&path);
    out.push(BankDonor {
        wad_path: slot.wad_path.clone(),
        path_hash: slot.path_hash,
        path,
        data_offset: slot.data_offset,
        spec: slot.spec,
        kind,
        tier,
    });
}

fn champion_bank_candidates(champion: &str) -> Vec<String> {
    let mut paths = Vec::new();
    let lower = champion.to_ascii_lowercase();
    let skins = std::iter::once("base".to_owned()).chain((1..=99).flat_map(|n| {
        if n < 10 {
            vec![format!("skin0{n}"), format!("skin{n}")]
        } else {
            vec![format!("skin{n}")]
        }
    }));
    for skin in skins {
        for bus in ["sfx", "mus"] {
            for suffix in ["events", "audio"] {
                paths.push(format!(
                    "assets/sounds/wwise2016/sfx/characters/{lower}/skins/{skin}/{lower}_{skin}_{bus}_{suffix}.bnk"
                ));
            }
        }
    }
    paths
}

fn champion_mount_names(hosts: &HostIndex) -> Vec<String> {
    hosts
        .iter()
        .filter(|(_, slots)| {
            slots.first().is_some_and(|s| {
                s.wad_path
                    .parent()
                    .and_then(|p| p.file_name())
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.eq_ignore_ascii_case("Champions"))
            })
        })
        .map(|(mount, _)| mount.clone())
        .filter(|mount| !mount.contains('.'))
        .collect()
}

#[must_use]
pub fn discover_bank_donors(
    hosts: &HostIndex,
    referenced_lower: &HashSet<String>,
    replaced: &HashSet<u64>,
    used: &HashSet<(PathBuf, u64)>,
) -> Vec<BankDonor> {
    let mut donors = Vec::new();
    let mut seen: HashSet<(PathBuf, u64)> = used.clone();

    for champion in champion_mount_names(hosts) {
        let Some(slots) = hosts.get(&champion) else {
            continue;
        };
        let by_hash: HashMap<u64, &HostSlot> = slots
            .iter()
            .filter(|s| !s.shared)
            .map(|s| (s.path_hash, s))
            .collect();
        for path in champion_bank_candidates(&champion) {
            if referenced_lower.contains(&path) {
                continue;
            }
            let hash = wad_path_hash(&path);
            if replaced.contains(&hash) {
                continue;
            }
            if let Some(slot) = by_hash.get(&hash) {
                add_donor(&mut donors, &mut seen, slot, path, 1);
            }
        }
    }

    for (mount, list) in [
        ("map11", MAP11_EVENTS_DONORS.as_slice()),
        ("map12", MAP12_EVENTS_DONORS.as_slice()),
    ] {
        let Some(slots) = hosts.get(mount) else {
            continue;
        };
        let by_hash: HashMap<u64, &HostSlot> = slots
            .iter()
            .filter(|s| !s.shared)
            .map(|s| (s.path_hash, s))
            .collect();
        for events_path in list {
            for candidate in [
                (*events_path).to_owned(),
                events_path.replace("_events.bnk", "_audio.bnk"),
            ] {
                if referenced_lower.contains(&candidate) {
                    continue;
                }
                let hash = wad_path_hash(&candidate);
                if replaced.contains(&hash) {
                    continue;
                }
                if let Some(slot) = by_hash.get(&hash) {
                    add_donor(&mut donors, &mut seen, slot, candidate, 2);
                }
            }
        }
    }

    donors.sort_by_key(|d| (d.tier, d.spec.usz, d.spec.csz, d.path_hash));
    donors
}

#[cfg(test)]
mod tests;
