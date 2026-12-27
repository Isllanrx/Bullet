use std::collections::{BTreeMap, BTreeSet};

use bullet_wad::prop::tree::{self, Field, Value};
use bullet_wad::prop::{PropFile, parse_prop_file};

use self::camera_effects::mentions;
use super::add_conditions;
use crate::error::ClassicError;
use crate::form_vfx::form_key_aliases;
use crate::gear_toggle::{bin_error, h, named, pointer};
use crate::vfx_markers::{FIELD_EMBED, FIELD_LIST2, embed, raw_text};

pub mod bone_effects;
pub mod camera_effects;
pub mod effect_keys;
pub mod fixed_looks;
pub mod paired_effects;
pub mod special_looks;

const SKIN_CLASS: &str = "SkinCharacterDataProperties";
const SLOT_LETTERS: [&str; 4] = ["q", "w", "e", "r"];
const MIN_WORD: usize = 3;

pub type EffectKeys = BTreeMap<u32, u32>;

fn words(name: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut last_lower = false;
    for ch in name.chars() {
        if !ch.is_ascii_alphabetic() {
            last_lower = false;
            out.push(String::new());
            continue;
        }
        if out.is_empty() || (ch.is_ascii_uppercase() && last_lower) {
            out.push(String::new());
        }
        if let Some(word) = out.last_mut() {
            word.push(ch.to_ascii_lowercase());
        }
        last_lower = ch.is_ascii_lowercase();
    }
    out.retain(|word| word.len() >= MIN_WORD);
    out
}

fn resolver_of(file: &PropFile) -> Result<Option<(usize, EffectKeys)>, ClassicError> {
    for (at, entry) in file.entries.iter().enumerate() {
        if entry.class_hash != h("ResourceResolver") {
            continue;
        }
        let fields = tree::parse_fields(&entry.body).map_err(bin_error)?;
        if let Some(Value::Map { entries, .. }) = tree::field(&fields, h("resourceMap")) {
            let map = entries
                .iter()
                .filter_map(|(k, v)| Some((k.as_u32()?, v.as_u32()?)))
                .collect();
            return Ok(Some((at, map)));
        }
    }
    Ok(None)
}

pub fn effect_systems(skin_bin: &[u8]) -> Result<BTreeSet<u32>, ClassicError> {
    let file = parse_prop_file(skin_bin).map_err(bin_error)?;
    Ok(resolver_of(&file)?
        .map(|(_, keys)| keys.into_values().filter(|system| *system != 0).collect())
        .unwrap_or_default())
}

pub fn own_effects(skin_bin: &[u8], default_bin: &[u8]) -> Result<EffectKeys, ClassicError> {
    let keys = |bin: &[u8]| -> Result<EffectKeys, ClassicError> {
        let file = parse_prop_file(bin).map_err(bin_error)?;
        Ok(resolver_of(&file)?
            .map(|(_, keys)| keys)
            .unwrap_or_default())
    };
    let default = keys(default_bin)?;
    let mut own = keys(skin_bin)?;
    own.retain(|key, _| !default.contains_key(key));
    Ok(own)
}

pub fn unplayed_effects(
    skin_bin: &[u8],
    default_bin: &[u8],
    graphs: &[Vec<u8>],
) -> Result<EffectKeys, ClassicError> {
    let mut own = own_effects(skin_bin, default_bin)?;
    if own.is_empty() {
        return Ok(own);
    }
    let file = parse_prop_file(skin_bin).map_err(bin_error)?;
    let aliases = resolver_of(&file)?
        .map(|(_, keys)| form_key_aliases(keys.into_keys()))
        .unwrap_or_default();
    own.retain(|key, _| {
        !aliases.contains(key)
            && !graphs.iter().any(|graph| mentions(graph, *key))
            && !file
                .entries
                .iter()
                .any(|e| e.class_hash == h(SKIN_CLASS) && mentions(&e.body, *key))
    });
    Ok(own)
}

pub fn system_names(
    file: &PropFile,
    wanted: &BTreeSet<u32>,
) -> Result<BTreeMap<u32, String>, ClassicError> {
    let mut out = BTreeMap::new();
    for entry in file.entries.iter().filter(|e| wanted.contains(&e.key_hash)) {
        let fields = tree::parse_fields(&entry.body).map_err(bin_error)?;
        if let Some(name) = tree::field(&fields, h("particleName")).and_then(raw_text) {
            out.insert(entry.key_hash, name);
        }
    }
    Ok(out)
}

fn held(condition: Value, effects: Vec<Vec<Field>>) -> Vec<Field> {
    vec![
        named("OwnerCondition", condition),
        named(
            "PersistentVfxs",
            Value::List {
                kind: FIELD_LIST2,
                element: FIELD_EMBED,
                items: effects
                    .into_iter()
                    .map(|effect| embed("PersistentVfxData", effect))
                    .collect(),
            },
        ),
    ]
}

fn hold(file: &mut PropFile, conditions: Vec<Vec<Field>>) -> Result<bool, ClassicError> {
    let Some(entry) = file
        .entries
        .iter_mut()
        .find(|e| e.class_hash == h(SKIN_CLASS))
    else {
        return Ok(false);
    };
    let mut fields = tree::parse_fields(&entry.body).map_err(bin_error)?;
    let conditions = conditions
        .into_iter()
        .map(|condition| pointer("PersistentEffectConditionData", condition))
        .collect();
    add_conditions(&mut fields, conditions);
    entry.body = tree::write_fields(&fields).map_err(bin_error)?;
    Ok(true)
}

#[cfg(test)]
mod tests;
