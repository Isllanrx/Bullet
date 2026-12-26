use std::collections::{BTreeMap, BTreeSet};

use bullet_wad::prop::tree::{self, Value};
use bullet_wad::prop::{parse_prop_file, serialize_prop_file};

use super::camera_effects::mentions;
use super::{EffectKeys, resolver_of, system_names};
use crate::error::ClassicError;
use crate::gear_toggle::{bin_error, h};
use crate::vfx_markers::{FIELD_LINK, raw};

const SPELL_CLASS: &str = "SpellObject";
const FOR_ALLIES: &str = "_ally";
const FOR_OWNER: &str = "_self";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffectKeyRepair {
    pub skin: Vec<u8>,
    pub effects: Vec<(String, String)>,
}

struct Look {
    keys: EffectKeys,
    names: BTreeMap<u32, String>,
}

type NamesIn<'a> =
    dyn Fn(&[u8], &BTreeSet<u32>) -> Result<BTreeMap<u32, String>, ClassicError> + 'a;

fn look_of(
    keys: EffectKeys,
    bin: &[u8],
    needed: &BTreeSet<u32>,
    names_in: &NamesIn<'_>,
) -> Result<Look, ClassicError> {
    let all: BTreeSet<u32> = keys.values().copied().collect();
    let mut names = system_names(&parse_prop_file(bin).map_err(bin_error)?, &all)?;
    let missing: BTreeSet<u32> = needed
        .iter()
        .copied()
        .filter(|system| *system != 0 && !names.contains_key(system))
        .collect();
    if !missing.is_empty() {
        names.extend(names_in(bin, &missing)?);
    }
    Ok(Look { keys, names })
}

pub(super) fn part_of(name: &str) -> Option<String> {
    name.splitn(3, '_').nth(2).map(str::to_ascii_lowercase)
}

impl Look {
    fn part(&self, system: u32) -> Option<String> {
        self.names.get(&system).and_then(|name| part_of(name))
    }

    fn only_system(&self, accepts: impl Fn(u32, &str) -> bool) -> Option<u32> {
        let found: BTreeSet<u32> = self
            .keys
            .iter()
            .filter(|(key, system)| {
                self.part(**system)
                    .is_some_and(|part| accepts(**key, &part))
            })
            .map(|(_, system)| *system)
            .collect();
        match found.len() {
            1 => found.first().copied(),
            _ => None,
        }
    }

    fn picked_by_spell(&self, key: u32, wanted: &str, spells: &[&[u8]]) -> Option<u32> {
        let spell = spells.iter().find(|spell| mentions(spell, key))?;
        let longer = format!("{wanted}_");
        self.only_system(|other, part| part == wanted && mentions(spell, other))
            .or_else(|| {
                self.only_system(|other, part| part.starts_with(&longer) && mentions(spell, other))
            })
    }
}

pub fn effect_keys(
    skin_bin: &[u8],
    source: &[u8],
    default: &[u8],
    record: &[u8],
    names_in: &NamesIn<'_>,
) -> Result<Result<EffectKeyRepair, &'static str>, ClassicError> {
    let mut file = parse_prop_file(skin_bin).map_err(bin_error)?;
    let default_table = resolver_of(&parse_prop_file(default).map_err(bin_error)?)?;
    let (Some((at, keys)), Some((_, default_keys))) = (resolver_of(&file)?, default_table) else {
        return Ok(Err("no_effect_table"));
    };
    let record = parse_prop_file(record).map_err(bin_error)?;
    let spells: Vec<&[u8]> = record
        .entries
        .iter()
        .filter(|entry| entry.class_hash == h(SPELL_CLASS))
        .map(|entry| entry.body.as_slice())
        .collect();
    let (mut skin_needs, mut default_needs) = (BTreeSet::new(), BTreeSet::new());
    for (key, usual) in &default_keys {
        if *usual == 0 || keys.get(key) != Some(&0) {
            continue;
        }
        if let Some(spell) = spells.iter().find(|spell| mentions(spell, *key)) {
            default_needs.insert(*usual);
            skin_needs.extend(
                keys.iter()
                    .filter(|(other, _)| mentions(spell, **other))
                    .map(|(_, system)| *system),
            );
        }
    }
    let skin = look_of(keys, source, &skin_needs, names_in)?;
    let default = look_of(default_keys, default, &default_needs, names_in)?;

    let mut repairs = EffectKeys::new();
    let mut effects = Vec::new();
    for (key, system) in &skin.keys {
        let Some(usual) = default.keys.get(key).filter(|usual| **usual != 0) else {
            continue;
        };
        let Some(wanted) = default.part(*usual) else {
            continue;
        };
        let better = if *system == 0 {
            skin.picked_by_spell(*key, &wanted, &spells)
        } else if skin.part(*system) == Some(format!("{wanted}{FOR_ALLIES}")) {
            let own = format!("{wanted}{FOR_OWNER}");
            skin.only_system(|_, part| part == own)
        } else {
            None
        };
        if let Some(better) = better {
            repairs.insert(*key, better);
            effects.push((wanted, skin.names.get(&better).cloned().unwrap_or_default()));
        }
    }
    if repairs.is_empty() {
        return Ok(Err("no_effect_key_to_repair"));
    }
    let entry = &mut file.entries[at];
    let mut fields = tree::parse_fields(&entry.body).map_err(bin_error)?;
    for field in &mut fields {
        let Value::Map { entries, .. } = &mut field.value else {
            continue;
        };
        for (key, system) in entries {
            if let Some(better) = key.as_u32().and_then(|key| repairs.get(&key)) {
                *system = raw(FIELD_LINK, better.to_le_bytes().to_vec());
            }
        }
    }
    entry.body = tree::write_fields(&fields).map_err(bin_error)?;
    Ok(Ok(EffectKeyRepair {
        skin: serialize_prop_file(&file).map_err(bin_error)?,
        effects,
    }))
}

#[cfg(test)]
mod tests;
