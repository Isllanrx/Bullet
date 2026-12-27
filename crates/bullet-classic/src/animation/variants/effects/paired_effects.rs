use std::collections::{BTreeMap, BTreeSet};

use bullet_wad::prop::{parse_prop_file, serialize_prop_file};

use super::super::{SpellState, has_buff};
use super::{SLOT_LETTERS, held, hold, words};
use crate::error::ClassicError;
use crate::gear_toggle::{bin_error, hash_value, named};
use crate::vfx_markers::text;

const ATTACHMENT: &str = "buffbone";
const SIDES: [&str; 2] = ["left", "right"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairedEffect {
    pub skin: Vec<u8>,
    pub effect: String,
    pub buff: String,
    pub bones: [String; 2],
}

#[must_use]
pub fn sided_effect(name: &str) -> Option<(usize, String)> {
    let mut parts = name.splitn(4, '_').skip(2);
    let (letter, rest) = (parts.next()?.to_ascii_lowercase(), parts.next()?);
    let slot = SLOT_LETTERS.iter().position(|slot| *slot == letter)?;
    let mut words = words(rest);
    let sided = words.len();
    words.retain(|word| !SIDES.contains(&word.as_str()));
    match (sided - words.len(), words.as_slice()) {
        (1, [word]) => Some((slot, word.clone())),
        _ => None,
    }
}

fn pair_of(word: &str, attachments: &[&String]) -> Option<[String; 2]> {
    let named: Vec<&&String> = attachments
        .iter()
        .filter(|bone| words(bone).iter().any(|w| w.starts_with(word)))
        .collect();
    let on = |side: &str| {
        named
            .iter()
            .find(|bone| bone.to_ascii_lowercase().starts_with(side))
    };
    match (named.len(), on("l_"), on("r_")) {
        (2, Some(left), Some(right)) => Some([left.as_str().to_owned(), right.as_str().to_owned()]),
        _ => None,
    }
}

pub fn paired_effect(
    skin_bin: &[u8],
    unused: &BTreeMap<String, u32>,
    own: &[String],
    default: &[String],
    states: &[SpellState],
) -> Result<Result<PairedEffect, &'static str>, ClassicError> {
    let default: BTreeSet<String> = default.iter().map(|b| b.to_ascii_lowercase()).collect();
    let attachments: Vec<&String> = own
        .iter()
        .filter(|bone| {
            let bone = bone.to_ascii_lowercase();
            bone.contains(ATTACHMENT) && !default.contains(&bone)
        })
        .collect();
    let found: Vec<(&String, u32, usize, [String; 2])> = unused
        .iter()
        .filter_map(|(name, key)| {
            let (slot, word) = sided_effect(name)?;
            Some((name, *key, slot, pair_of(&word, &attachments)?))
        })
        .collect();
    let [(name, key, slot, bones)] = found.as_slice() else {
        return Ok(Err(if found.is_empty() {
            "no_paired_effect"
        } else {
            "paired_effects_ambiguous"
        }));
    };
    let Some(state) = states.iter().find(|s| s.slot == *slot && s.has_buff) else {
        return Ok(Err("paired_effect_buff_unknown"));
    };
    let effects = bones
        .iter()
        .map(|bone| {
            vec![
                named("boneName", text(bone)),
                named("effectKey", hash_value(*key)),
            ]
        })
        .collect();
    let mut file = parse_prop_file(skin_bin).map_err(bin_error)?;
    if !hold(&mut file, vec![held(has_buff(&state.script), effects)])? {
        return Ok(Err("no_skin_object"));
    }
    Ok(Ok(PairedEffect {
        skin: serialize_prop_file(&file).map_err(bin_error)?,
        effect: (*name).clone(),
        buff: state.script.clone(),
        bones: bones.clone(),
    }))
}
