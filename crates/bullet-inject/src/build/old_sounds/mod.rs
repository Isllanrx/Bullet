use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};

use bullet_wad::WadFile;
use bullet_wad::hash::wad_path_hash;
use bullet_wad::writer::{WriterEntry, optimal_raw, payload_is, whole_payload};
use tracing::{info, warn};

use crate::build::overlay_builder::GameWad;
use crate::error::InjectError;

const HEADER: &[u8; 4] = b"BKHD";
const INDEX: &[u8; 4] = b"DIDX";
const SOUNDS: &[u8; 4] = b"DATA";
const CHUNK_START: usize = 8;
const SOUND_ALIGNMENT: usize = 16;

#[derive(Debug, PartialEq, Eq)]
struct SoundBank<'a> {
    header: &'a [u8],
    index: &'a [u8],
    sounds: &'a [u8],
}

fn number_at(bytes: &[u8], at: usize) -> Option<u32> {
    let end = at.checked_add(4)?;
    Some(u32::from_le_bytes(bytes.get(at..end)?.try_into().ok()?))
}

fn chunk<'a>(bytes: &'a [u8], tag: &[u8; 4]) -> Option<(&'a [u8], &'a [u8])> {
    if bytes.get(..4)? != tag {
        return None;
    }
    let size = usize::try_from(number_at(bytes, 4)?).ok()?;
    let end = CHUNK_START.checked_add(size)?;
    Some((bytes.get(CHUNK_START..end)?, bytes.get(end..)?))
}

fn sounds_only(bytes: &[u8]) -> Option<SoundBank<'_>> {
    let (header, rest) = chunk(bytes, HEADER)?;
    let (index, rest) = chunk(rest, INDEX)?;
    let (sounds, rest) = chunk(rest, SOUNDS)?;
    rest.is_empty().then_some(SoundBank {
        header,
        index,
        sounds,
    })
}

fn push_chunk(out: &mut Vec<u8>, tag: &[u8; 4], body: &[u8]) -> Option<()> {
    out.extend_from_slice(tag);
    out.extend_from_slice(&u32::try_from(body.len()).ok()?.to_le_bytes());
    out.extend_from_slice(body);
    Some(())
}

fn champion_bank(mount: &str) -> u64 {
    let champion = mount
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    wad_path_hash(&format!(
        "assets/sounds/wwise2016/sfx/characters/{champion}/skins/base/{champion}_base_sfx_audio.bnk"
    ))
}

fn with_current_header(old: &[u8], current: &[u8], own_id: Option<u32>) -> Option<Vec<u8>> {
    let bank = sounds_only(old)?;
    let (header, _) = chunk(current, HEADER)?;
    let (version, id) = (number_at(bank.header, 0)?, number_at(bank.header, 4)?);
    let (current_version, current_id) = (number_at(header, 0)?, number_at(header, 4)?);
    let outdated = version < current_version || version == current_version && id == 0;
    if !outdated || (version, id) == (current_version, current_id) {
        return None;
    }
    let mut header = header.to_vec();
    if let Some(own_id) = own_id {
        header.get_mut(4..8)?.copy_from_slice(&own_id.to_le_bytes());
    }
    let sounds_at = 3 * CHUNK_START + header.len() + bank.index.len();
    header.resize(
        header.len() + sounds_at.next_multiple_of(SOUND_ALIGNMENT) - sounds_at,
        0,
    );
    let mut out = Vec::with_capacity(old.len() + header.len());
    push_chunk(&mut out, HEADER, &header)?;
    push_chunk(&mut out, INDEX, bank.index)?;
    push_chunk(&mut out, SOUNDS, bank.sounds)?;
    Some(out)
}

pub(super) fn convert<'a>(
    game: &BTreeMap<String, GameWad>,
    mod_name: &str,
    mounts: impl Iterator<Item = (&'a String, &'a mut BTreeMap<u64, WriterEntry>)>,
    cancel: &AtomicBool,
) -> Result<(), InjectError> {
    let mut converted = 0usize;
    let (mut unread, mut first_error) = (0usize, None);
    for (name, entries) in mounts {
        let banks: Vec<u64> = entries
            .iter()
            .filter(|(_, entry)| payload_is(entry, |head| head.starts_with(HEADER)))
            .map(|(hash, _)| *hash)
            .collect();
        for hash in banks {
            if cancel.load(Ordering::Relaxed) {
                return Err(InjectError::Cancelled);
            }
            let holds = |bank: u64| {
                let own = game.get(name).filter(|wad| wad.contains(bank));
                own.or_else(|| game.values().find(|wad| wad.contains(bank)))
                    .map(|holder| (holder, bank))
            };
            let replaced = holds(hash);
            let own_id = replaced.is_none().then_some((hash & 0xffff_ffff) as u32);
            let Some((holder, bank)) = replaced.or_else(|| holds(champion_bank(name))) else {
                continue;
            };
            let current = match WadFile::open(&holder.path).and_then(|wad| wad.read(bank)) {
                Ok(current) => current,
                Err(e) => {
                    unread += 1;
                    first_error.get_or_insert_with(|| e.to_string());
                    continue;
                }
            };
            let old = entries.get(&hash).and_then(whole_payload);
            let Some(bank) = old
                .zip(current)
                .and_then(|(old, current)| with_current_header(&old, &current, own_id))
            else {
                continue;
            };
            let packed = optimal_raw(bank).map_err(|e| {
                InjectError::Overlay(format!(
                    "could not pack the converted sounds {hash:016x}: {e}"
                ))
            })?;
            entries.insert(hash, packed);
            converted += 1;
        }
    }
    if converted > 0 {
        info!(
            mod_name = %mod_name,
            converted,
            "Old sound banks of the mod now carry the header of the installed game's own banks"
        );
    }
    if let Some(first_error) = first_error {
        warn!(
            mod_name = %mod_name,
            unread,
            first_error = %first_error,
            "Game sound banks could not be read; old sounds of the mod may stay silent"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests;
