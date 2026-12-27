mod outcome;

pub use outcome::{PatchStats, entry_outcomes, report_unplaced};

use super::borrow::Refusal;
use super::plan::ModEntry;
use super::stats::entry_name;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

pub const KEPT_CAP: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    SkinBin,
    OtherBin,
    Mesh,
    Skeleton,
    Animation,
    Texture,
    Vfx,
    SfxEvents,
    SfxAudio,
    VoEvents,
    VoAudio,
    StringTable,
    Other,
    Unnamed,
}

const KINDS: [Kind; 14] = [
    Kind::SkinBin,
    Kind::OtherBin,
    Kind::Mesh,
    Kind::Skeleton,
    Kind::Animation,
    Kind::Texture,
    Kind::Vfx,
    Kind::SfxEvents,
    Kind::SfxAudio,
    Kind::VoEvents,
    Kind::VoAudio,
    Kind::StringTable,
    Kind::Other,
    Kind::Unnamed,
];

impl Kind {
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::SkinBin => "skin_bin",
            Self::OtherBin => "other_bin",
            Self::Mesh => "mesh",
            Self::Skeleton => "skeleton",
            Self::Animation => "animation",
            Self::Texture => "texture",
            Self::Vfx => "vfx",
            Self::SfxEvents => "sfx_events",
            Self::SfxAudio => "sfx_audio",
            Self::VoEvents => "vo_events",
            Self::VoAudio => "vo_audio",
            Self::StringTable => "string_table",
            Self::Other => "other",
            Self::Unnamed => "unnamed",
        }
    }

    #[must_use]
    pub fn of(path: &str) -> Self {
        if path.is_empty() {
            return Self::Unnamed;
        }
        let lower = path.to_ascii_lowercase().replace('\\', "/");
        let name = lower.rsplit('/').next().unwrap_or_default();
        let ext = name.rsplit_once('.').map_or("", |(_, ext)| ext);
        match ext {
            "bin" if lower.contains("/skins/") && name.starts_with("skin") => Self::SkinBin,
            "bin" => Self::OtherBin,
            "bnk" | "wpk" => match (is_vo(&lower, name), name.ends_with("_events.bnk")) {
                (true, true) => Self::VoEvents,
                (true, false) => Self::VoAudio,
                (false, true) => Self::SfxEvents,
                (false, false) => Self::SfxAudio,
            },
            "stringtable" => Self::StringTable,
            "txt" if lower.contains("data/menu/") => Self::StringTable,
            _ if lower.contains("/particles/") => Self::Vfx,
            "skn" | "scb" | "sco" => Self::Mesh,
            "skl" => Self::Skeleton,
            "anm" => Self::Animation,
            "tex" | "dds" | "png" | "tga" | "jpg" => Self::Texture,
            _ => Self::Other,
        }
    }
}

fn is_vo(lower: &str, name: &str) -> bool {
    lower.contains("/vo/") || name.contains("_vo_")
}

fn locale_segment(segment: &str) -> bool {
    let b = segment.as_bytes();
    b.len() == 5 && b[2] == b'_' && [b[0], b[1], b[3], b[4]].iter().all(u8::is_ascii_alphabetic)
}

#[must_use]
pub fn vo_locales(paths: impl IntoIterator<Item = impl AsRef<str>>) -> String {
    let mut locales = std::collections::BTreeSet::new();
    for path in paths {
        let lower = path.as_ref().to_ascii_lowercase().replace('\\', "/");
        let name = lower.rsplit('/').next().unwrap_or_default();
        if !is_vo(&lower, name) {
            continue;
        }
        let locale = lower
            .split('/')
            .find(|s| locale_segment(s))
            .unwrap_or("none");
        locales.insert(locale.to_owned());
    }
    if locales.is_empty() {
        "none".to_owned()
    } else {
        locales.into_iter().collect::<Vec<_>>().join(",")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeptReason {
    Dropped,
    NoSlot,
    PoolFull,
    NotPlaced,
}

impl KeptReason {
    #[must_use]
    pub fn text(self) -> &'static str {
        match self {
            Self::Dropped => "borrowed slot dropped, no placed BIN points at it",
            Self::NoSlot => "no host slot large enough",
            Self::PoolFull => "every donor slot that fits it is taken",
            Self::NotPlaced => "no slot took it",
        }
    }
}

#[derive(Debug, Default, Clone)]
pub struct ContentReport {
    pub summary: String,
    pub vo_locales: String,
    pub kept: Vec<String>,
    pub kept_total: usize,
    pub kept_bytes: u64,
    pub unreferenced: usize,
}

#[must_use]
pub fn capped<T>(items: impl IntoIterator<Item = T>, cap: usize) -> (Vec<T>, usize) {
    let mut shown = Vec::new();
    let mut total = 0usize;
    for item in items {
        total += 1;
        if shown.len() < cap {
            shown.push(item);
        }
    }
    (shown, total)
}

#[must_use]
pub fn report(
    entries: &[ModEntry],
    placed: &HashSet<u64>,
    overflow: &[usize],
    dropped: &[u64],
    refused: &HashMap<u64, Refusal>,
    unreferenced: &HashSet<u64>,
) -> ContentReport {
    let no_slot: HashSet<u64> = overflow
        .iter()
        .filter_map(|i| entries.get(*i))
        .map(|e| e.hash)
        .collect();
    let dropped: HashSet<u64> = dropped.iter().copied().collect();
    let mut rows = [(0usize, 0usize, 0u64); KINDS.len()];
    let mut kept: Vec<(usize, String)> = Vec::new();
    let mut kept_bytes = 0u64;
    let mut unreferenced_total = 0usize;
    let mut counted: HashSet<u64> = HashSet::new();
    for entry in entries {
        let kind = Kind::of(&entry.path);
        let size = entry.uncompressed_size as u64;
        let row = &mut rows[kind as usize];
        row.1 += 1;
        row.2 += size;
        if placed.contains(&entry.hash) {
            row.0 += 1;
            continue;
        }
        if !counted.insert(entry.hash) {
            continue;
        }
        if unreferenced.contains(&entry.hash) {
            unreferenced_total += 1;
            continue;
        }
        let reason = if dropped.contains(&entry.hash) {
            KeptReason::Dropped
        } else if refused.get(&entry.hash) == Some(&Refusal::PoolFull) {
            KeptReason::PoolFull
        } else if no_slot.contains(&entry.hash) {
            KeptReason::NoSlot
        } else {
            KeptReason::NotPlaced
        };
        kept_bytes += size;
        kept.push((
            entry.uncompressed_size,
            format!(
                "{} [{}] {} B: {}",
                entry_name(entry),
                kind.label(),
                entry.uncompressed_size,
                reason.text()
            ),
        ));
    }
    kept.sort_by_key(|(size, _)| Reverse(*size));
    let (kept, kept_total) = capped(kept.into_iter().map(|(_, line)| line), KEPT_CAP);
    let parts: Vec<String> = KINDS
        .iter()
        .zip(rows.iter())
        .filter(|(_, (_, total, _))| *total > 0)
        .map(|(kind, (placed, total, bytes))| {
            format!("{} {placed}/{total} {bytes} B", kind.label())
        })
        .collect();
    ContentReport {
        summary: if parts.is_empty() {
            "none".to_owned()
        } else {
            parts.join(", ")
        },
        vo_locales: vo_locales(entries.iter().map(|e| e.path.as_str())),
        kept,
        kept_total,
        kept_bytes,
        unreferenced: unreferenced_total,
    }
}

#[cfg(test)]
mod tests;
