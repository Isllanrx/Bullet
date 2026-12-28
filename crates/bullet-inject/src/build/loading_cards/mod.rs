use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};

use bullet_wad::hash::wad_path_hash;
use bullet_wad::writer::{WriterEntry, optimal_raw, whole_payload};
use bullet_wad::{TexInfo, WadFile, resized_tex, tex_info};
use tracing::{info, warn};

use crate::build::overlay_builder::GameWad;
use crate::error::InjectError;

const SKIN_NUMBERS: u32 = 200;
const TEX_HEADER_BYTES: usize = 12;

fn card_names(mount: &str) -> impl Iterator<Item = String> {
    let champion = mount
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    (0..SKIN_NUMBERS).flat_map(move |number| {
        let folder = match number {
            0 => "base".to_owned(),
            _ => format!("skin{number:02}"),
        };
        let start = format!("assets/characters/{champion}/skins/{folder}/{champion}loadscreen");
        [
            format!("{start}.tex"),
            format!("{start}_{number}.tex"),
            format!("{start}_{number}_unmasked.tex"),
        ]
    })
}

fn current_size(wad: &WadFile, card: u64) -> Option<TexInfo> {
    match wad.read_prefix(card, TEX_HEADER_BYTES) {
        Ok(header) => header.as_deref().and_then(tex_info),
        Err(e) => {
            warn!(error = %e, "A loading picture of the game could not be read; the one of the mod stays as it came");
            None
        }
    }
}

fn at_current_size(old: &[u8], current: TexInfo) -> Option<Vec<u8>> {
    let own = tex_info(old)?;
    if (own.width, own.height) == (current.width, current.height) {
        return None;
    }
    let width = u16::try_from(current.width).ok()?;
    let height = u16::try_from(current.height).ok()?;
    let resized = resized_tex(old, width, height);
    if resized.is_none() {
        warn!(
            mod_size = %format!("{}x{}", own.width, own.height),
            game_size = %format!("{width}x{height}"),
            format = own.format,
            "A loading picture of the mod has another size and cannot be converted; it may look cut"
        );
    }
    resized
}

pub(super) fn convert<'a>(
    game: &BTreeMap<String, GameWad>,
    mod_name: &str,
    mounts: impl Iterator<Item = (&'a String, &'a mut BTreeMap<u64, WriterEntry>)>,
    cancel: &AtomicBool,
) -> Result<(), InjectError> {
    let mut converted = 0usize;
    for (name, entries) in mounts {
        let Some(own) = game.get(name) else {
            continue;
        };
        let cards: Vec<u64> = card_names(name)
            .map(|path| wad_path_hash(&path))
            .filter(|card| entries.contains_key(card) && own.contains(*card))
            .collect();
        if cards.is_empty() {
            continue;
        }
        if cancel.load(Ordering::Relaxed) {
            return Err(InjectError::Cancelled);
        }
        let wad = match WadFile::open(&own.path) {
            Ok(wad) => wad,
            Err(e) => {
                warn!(mod_name = %mod_name, error = %e, "The game archive could not be opened; loading pictures of the mod keep their size");
                continue;
            }
        };
        for card in cards {
            let Some(entry) = entries.get(&card).filter(|entry| {
                wad.entry(card)
                    .is_some_and(|game| game.uncompressed_size as u64 != entry.uncompressed_size)
            }) else {
                continue;
            };
            let resized = current_size(&wad, card)
                .zip(whole_payload(entry))
                .and_then(|(current, old)| at_current_size(&old, current));
            let Some(resized) = resized else {
                continue;
            };
            let packed = optimal_raw(resized).map_err(|e| {
                InjectError::Overlay(format!(
                    "could not pack the converted loading picture {card:016x}: {e}"
                ))
            })?;
            entries.insert(card, packed);
            converted += 1;
        }
    }
    if converted > 0 {
        info!(
            mod_name = %mod_name,
            converted,
            "Loading pictures of the mod were resized to the size the installed game draws"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests;
