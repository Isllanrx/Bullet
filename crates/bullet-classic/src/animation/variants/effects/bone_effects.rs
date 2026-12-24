use std::collections::{BTreeMap, BTreeSet};

use bullet_wad::prop::tree::{self, Value};
use bullet_wad::prop::{PropFile, parse_prop_file, serialize_prop_file};

use super::super::{SpellState, all_true, has_buff, not};
use super::{EffectKeys, held, hold, resolver_of};
use crate::error::ClassicError;
use crate::form_state::one_true;
use crate::gear_toggle::{bin_error, h, hash_value, named};
use crate::vfx_markers::{raw_text, text};

const SLOT_LETTERS: [&str; 4] = ["q", "w", "e", "r"];
const MIN_WORD: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoneEffects {
    pub skin: Vec<u8>,
    pub bone: String,
    pub effects: Vec<String>,
}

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

#[must_use]
pub fn state_bone(own: &[String], default: &[String], script: &str) -> Option<String> {
    let default: BTreeSet<String> = default.iter().map(|b| b.to_ascii_lowercase()).collect();
    let script = words(script);
    let matching: Vec<&String> = own
        .iter()
        .filter(|bone| !default.contains(&bone.to_ascii_lowercase()))
        .filter(|bone| {
            let bone = words(bone);
            !bone.is_empty() && bone.iter().all(|word| script.contains(word))
        })
        .collect();
    match matching.as_slice() {
        [bone] => Some((*bone).clone()),
        _ => None,
    }
}

fn cast_effects(
    systems: &PropFile,
    keys: &EffectKeys,
    default: &EffectKeys,
    slot: usize,
) -> Result<BTreeMap<String, u32>, ClassicError> {
    let marker = format!("_{}_cas_", SLOT_LETTERS[slot.min(SLOT_LETTERS.len() - 1)]);
    let mut out = BTreeMap::new();
    for (key, target) in keys.iter().filter(|(key, _)| default.contains_key(key)) {
        let Some(system) = systems.entries.iter().find(|e| e.key_hash == *target) else {
            continue;
        };
        let fields = tree::parse_fields(&system.body).map_err(bin_error)?;
        let Some(name) = tree::field(&fields, h("particleName")).and_then(raw_text) else {
            continue;
        };
        let numbered = name
            .to_ascii_lowercase()
            .split_once(&marker)
            .is_some_and(|(_, end)| {
                !end.is_empty() && end.bytes().all(|byte| byte.is_ascii_digit())
            });
        if numbered {
            out.insert(name, *key);
        }
    }
    Ok(out)
}

pub fn bone_effects(
    skin_bin: &[u8],
    systems_bin: &[u8],
    default_bin: &[u8],
    bone: &str,
    state: &SpellState,
) -> Result<Result<BoneEffects, &'static str>, ClassicError> {
    let mut file = parse_prop_file(skin_bin).map_err(bin_error)?;
    let systems = parse_prop_file(systems_bin).map_err(bin_error)?;
    let default = parse_prop_file(default_bin).map_err(bin_error)?;
    let (Some((at, keys)), Some((_, default))) = (resolver_of(&file)?, resolver_of(&default)?)
    else {
        return Ok(Err("no_effect_table"));
    };
    let effects = cast_effects(&systems, &keys, &default, state.slot)?;
    let buff = || has_buff(&state.script);
    let empowered = || match state.empowered.as_slice() {
        [only] => has_buff(only),
        several => one_true(several.iter().map(|name| has_buff(name)).collect()),
    };
    let conditions = match (effects.len(), state.empowered.is_empty()) {
        (1, _) => vec![buff()],
        (2, false) => vec![
            all_true(vec![buff(), not(empowered())]),
            all_true(vec![buff(), empowered()]),
        ],
        (0, _) => return Ok(Err("no_cast_effect")),
        _ => return Ok(Err("cast_effects_ambiguous")),
    };
    let own_key = |key: u32| h(&format!("Bullet/Held_{key:08x}"));
    let held_effects = effects
        .values()
        .zip(conditions)
        .map(|(key, condition)| {
            held(
                condition,
                vec![
                    named("boneName", text(bone)),
                    named("effectKey", hash_value(own_key(*key))),
                ],
            )
        })
        .collect();
    let mut resolver = tree::parse_fields(&file.entries[at].body).map_err(bin_error)?;
    if let Some(Value::Map { entries, .. }) = tree::field_mut(&mut resolver, h("resourceMap")) {
        for (key, _) in entries.iter_mut() {
            if let Some(old) = key
                .as_u32()
                .filter(|old| effects.values().any(|k| k == old))
            {
                *key = hash_value(own_key(old));
            }
        }
    }
    file.entries[at].body = tree::write_fields(&resolver).map_err(bin_error)?;
    if !hold(&mut file, held_effects)? {
        return Ok(Err("no_skin_object"));
    }
    Ok(Ok(BoneEffects {
        skin: serialize_prop_file(&file).map_err(bin_error)?,
        bone: bone.to_owned(),
        effects: effects.into_keys().collect(),
    }))
}
