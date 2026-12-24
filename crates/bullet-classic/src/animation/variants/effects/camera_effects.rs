use std::collections::BTreeMap;

use bullet_wad::prop::tree::Field;
use bullet_wad::prop::{parse_prop_file, serialize_prop_file};

use super::super::{SpellState, spell_lasts};
use super::{held, hold};
use crate::error::ClassicError;
use crate::gear_toggle::{bin_error, hash_value, named};
use crate::vfx_markers::raw;

const FIELD_BOOL: u8 = 1;
const SLOT_LETTERS: [&str; 4] = ["q", "w", "e", "r"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CameraEffects {
    pub skin: Vec<u8>,
    pub effects: Vec<(String, String)>,
}

fn yes(name: &str) -> Field {
    named(name, raw(FIELD_BOOL, vec![1]))
}

#[must_use]
pub fn camera_slot(name: &str) -> Option<usize> {
    let name = name.to_ascii_lowercase();
    let (head, last) = name.rsplit_once('_')?;
    let kind = last.strip_prefix("camera")?;
    if !kind.bytes().all(|byte| byte.is_ascii_alphabetic()) {
        return None;
    }
    let (_, slot) = head.rsplit_once('_')?;
    SLOT_LETTERS.iter().position(|letter| *letter == slot)
}

pub fn camera_effects(
    skin_bin: &[u8],
    unused: &BTreeMap<String, u32>,
    states: &[SpellState],
) -> Result<Result<CameraEffects, &'static str>, ClassicError> {
    let mut by_slot: BTreeMap<usize, Vec<(&String, u32)>> = BTreeMap::new();
    for (name, key) in unused {
        if let Some(slot) = camera_slot(name) {
            by_slot.entry(slot).or_default().push((name, *key));
        }
    }
    if by_slot.is_empty() {
        return Ok(Err("no_camera_effect"));
    }
    let mut effects = Vec::new();
    let mut conditions = Vec::new();
    for (slot, found) in by_slot {
        let [(name, key)] = found.as_slice() else {
            return Ok(Err("camera_effects_ambiguous"));
        };
        let Some(state) = states.iter().find(|state| state.slot == slot) else {
            return Ok(Err("camera_effect_spell_unknown"));
        };
        effects.push(((*name).clone(), state.script.clone()));
        let mut condition = held(
            spell_lasts(state),
            vec![
                named("effectKey", hash_value(*key)),
                yes("ShowToOwnerOnly"),
                yes("AttachToCamera"),
            ],
        );
        condition.push(yes("ForceRenderVfx"));
        conditions.push(condition);
    }
    let mut file = parse_prop_file(skin_bin).map_err(bin_error)?;
    if !hold(&mut file, conditions)? {
        return Ok(Err("no_skin_object"));
    }
    Ok(Ok(CameraEffects {
        skin: serialize_prop_file(&file).map_err(bin_error)?,
        effects,
    }))
}

#[must_use]
pub fn mentions(bytes: &[u8], key: u32) -> bool {
    bytes.windows(4).any(|window| window == key.to_le_bytes())
}
