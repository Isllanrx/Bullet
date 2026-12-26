pub mod audit;
mod host;

pub use host::{host_bank, is_bank};

use crate::build::wadalign::host_index::{HostIndex, HostSlot};
use crate::build::wadalign::plan::Placement;
use bullet_wad::CompressionType;
use bullet_wad::hash::wad_path_hash;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BankKind {
    Events,
    Audio,
    Wpk,
    Other,
}

#[must_use]
pub fn bank_kind(path: &str) -> BankKind {
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".wpk") {
        BankKind::Wpk
    } else if lower.ends_with("_events.bnk") {
        BankKind::Events
    } else if lower.ends_with("_audio.bnk") {
        BankKind::Audio
    } else {
        BankKind::Other
    }
}

#[must_use]
pub fn is_bank_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.ends_with(".bnk") || lower.ends_with(".wpk")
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

impl BankDonor {
    pub fn placement(&self, chunk: Vec<u8>) -> Placement {
        Placement {
            wad_path: self.wad_path.clone(),
            data_offset: self.data_offset,
            checksum: self.spec.checksum,
            chunk,
        }
    }
}

pub const SHARED_MAP_EVENTS_DONORS: [&str; 2] = [
    "assets/sounds/wwise2016/sfx/shared/items_sightward_skin09_events.bnk",
    "assets/sounds/wwise2016/sfx/shared/env_map11_bloom2025_events.bnk",
];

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

const MAP11_ONLY_EVENTS_DONORS: [&str; 1] =
    ["assets/sounds/wwise2016/sfx/shared/mode_ruby_global_sfx_events.bnk"];

const MAP12_ONLY_EVENTS_DONORS: [&str; 3] = [
    "assets/sounds/wwise2016/sfx/shared/mode_jade_sfx_events.bnk",
    "assets/sounds/wwise2016/sfx/shared/mode_slime2018_sfx_events.bnk",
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

fn skin_tokens() -> Vec<String> {
    std::iter::once("base".to_owned())
        .chain((1..=99).flat_map(|n| {
            if n < 10 {
                vec![format!("skin0{n}"), format!("skin{n}")]
            } else {
                vec![format!("skin{n}")]
            }
        }))
        .collect()
}

fn champion_bank_candidates(champion: &str, locale: Option<&str>) -> Vec<String> {
    let mut paths = Vec::new();
    let lower = champion.to_ascii_lowercase();
    for skin in skin_tokens() {
        if let Some(loc) = locale {
            let loc_low = loc.to_ascii_lowercase();
            paths.push(format!(
                "assets/sounds/wwise2016/vo/{loc_low}/characters/{lower}/skins/{skin}/{lower}_{skin}_vo_events.bnk"
            ));
            paths.push(format!(
                "assets/sounds/wwise2016/vo/{loc_low}/characters/{lower}/skins/{skin}/{lower}_{skin}_vo_audio.bnk"
            ));
            paths.push(format!(
                "assets/sounds/wwise2016/vo/{loc_low}/characters/{lower}/skins/{skin}/{lower}_{skin}_vo_audio.wpk"
            ));
        } else {
            for bus in ["sfx", "mus"] {
                for suffix in ["events", "audio"] {
                    paths.push(format!(
                        "assets/sounds/wwise2016/sfx/characters/{lower}/skins/{skin}/{lower}_{skin}_{bus}_{suffix}.bnk"
                    ));
                }
                paths.push(format!(
                    "assets/sounds/wwise2016/sfx/characters/{lower}/skins/{skin}/{lower}_{skin}_{bus}_audio.wpk"
                ));
            }
        }
    }
    paths
}

fn champion_mounts(hosts: &HostIndex) -> Vec<(String, String, Option<String>)> {
    let mut out = Vec::new();
    for (mount, slots) in hosts {
        let is_champ = slots.first().is_some_and(|s| {
            s.wad_path
                .parent()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case("Champions"))
        });
        if !is_champ {
            continue;
        }
        match mount.split_once('.') {
            Some((champ, loc)) => out.push((mount.clone(), champ.to_owned(), Some(loc.to_owned()))),
            None => out.push((mount.clone(), mount.clone(), None)),
        }
    }
    out.sort_unstable();
    out
}

struct BankCollector<'a> {
    hosts: &'a HostIndex,
    referenced_lower: &'a HashSet<String>,
    replaced: &'a HashSet<u64>,
    seen: HashSet<(PathBuf, u64)>,
    out: Vec<BankDonor>,
}

impl<'a> BankCollector<'a> {
    fn collect_map_list(&mut self, mount: &str, list: &[&str], tier: u8) {
        let Some(slots) = self.hosts.get(mount) else {
            return;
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
                events_path.replace("_events.bnk", "_audio.wpk"),
            ] {
                if self.referenced_lower.contains(&candidate) {
                    continue;
                }
                let hash = wad_path_hash(&candidate);
                if self.replaced.contains(&hash) {
                    continue;
                }
                if let Some(slot) = by_hash.get(&hash) {
                    add_donor(&mut self.out, &mut self.seen, slot, candidate, tier);
                }
            }
        }
    }
}

#[must_use]
pub fn discover_bank_donors(
    hosts: &HostIndex,
    referenced_lower: &HashSet<String>,
    replaced: &HashSet<u64>,
    used: &HashSet<(PathBuf, u64)>,
) -> Vec<BankDonor> {
    discover_bank_donors_for_map(hosts, None, referenced_lower, replaced, used)
}

#[must_use]
pub fn donor_map(map_id: Option<u32>) -> u32 {
    map_id
        .filter(|id| matches!(id, 12 | 30 | 453))
        .unwrap_or(11)
}

#[must_use]
pub fn discover_bank_donors_for_map(
    hosts: &HostIndex,
    map_id: Option<u32>,
    referenced_lower: &HashSet<String>,
    replaced: &HashSet<u64>,
    used: &HashSet<(PathBuf, u64)>,
) -> Vec<BankDonor> {
    let mut collector = BankCollector {
        hosts,
        referenced_lower,
        replaced,
        seen: used.clone(),
        out: Vec::new(),
    };

    for (mount, champion, locale) in champion_mounts(hosts) {
        let Some(slots) = hosts.get(&mount) else {
            continue;
        };
        let by_hash: HashMap<u64, &HostSlot> = slots
            .iter()
            .filter(|s| !s.shared)
            .map(|s| (s.path_hash, s))
            .collect();
        for path in champion_bank_candidates(&champion, locale.as_deref()) {
            if referenced_lower.contains(&path) {
                continue;
            }
            let hash = wad_path_hash(&path);
            if replaced.contains(&hash) {
                continue;
            }
            if let Some(slot) = by_hash.get(&hash) {
                add_donor(&mut collector.out, &mut collector.seen, slot, path, 1);
            }
        }
    }

    let donor_map = donor_map(map_id);
    let primary_map = match donor_map {
        12 => "map12",
        30 => "map30",
        453 => "map453",
        _ => "map11",
    };

    if hosts.contains_key(primary_map) {
        collector.collect_map_list(primary_map, &SHARED_MAP_EVENTS_DONORS, 2);
    } else {
        for fallback in ["map11", "map12"] {
            collector.collect_map_list(fallback, &SHARED_MAP_EVENTS_DONORS, 2);
        }
    }

    match donor_map {
        12 => collector.collect_map_list("map12", &MAP12_ONLY_EVENTS_DONORS, 3),
        453 => collector.collect_map_list("map453", &MAP12_ONLY_EVENTS_DONORS, 3),
        30 => collector.collect_map_list("map30", &SHARED_MAP_EVENTS_DONORS, 3),
        _ => collector.collect_map_list("map11", &MAP11_ONLY_EVENTS_DONORS, 3),
    }

    collector
        .out
        .sort_by_key(|d| (d.tier, d.spec.usz, d.spec.csz, d.path_hash, d.data_offset));
    collector.out
}

#[cfg(test)]
mod tests;
