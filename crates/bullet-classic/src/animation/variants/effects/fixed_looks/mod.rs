use bullet_wad::prop::tree::{self, Value};
use bullet_wad::prop::{PropEntry, parse_prop_file, serialize_prop_file};

use super::special_looks::Model;
use super::{SKIN_CLASS, resolver_of};
use crate::error::ClassicError;
use crate::form_marker::show_at_start;
use crate::form_vfx::rename;
use crate::gear_toggle::{bin_error, h, hash_value, named};
use crate::vfx_markers::{FIELD_EMBED, FIELD_LINK, FIELD_LIST, embed, raw, text};

const EMITTERS: &str = "complexEmitterDefinitionData";

pub struct FixedLook {
    alias: &'static str,
    skin: u32,
    answers: &'static [(u32, &'static str)],
    joined: &'static [(&'static str, &'static [&'static str])],
    worn: &'static [(&'static str, &'static str)],
    shown: &'static [&'static str],
}

const LOOKS: [FixedLook; 6] = [
    FixedLook {
        alias: "Pyke",
        skin: 45,
        answers: &[(0x3f9f_85c6, "Pyke_Skin45_R_AOE_5")],
        joined: &[],
        worn: &[],
        shown: &[],
    },
    FixedLook {
        alias: "Rumble",
        skin: 3,
        answers: &[(0x74ad_149b, "Rumble_Skin03_R_tar_team_green")],
        joined: &[(
            "Rumble_Skin03_R_tar_team_green",
            &[
                "Rumble_Skin03_R_Crater_01",
                "Rumble_Skin03_R_Crater_02",
                "Rumble_Skin03_R_Crater_03",
                "Rumble_Skin03_R_Crater_04",
                "Rumble_Skin03_R_Crater_05",
                "Rumble_Skin03_R_Crater_06",
            ],
        )],
        worn: &[],
        shown: &[],
    },
    FixedLook {
        alias: "Chogath",
        skin: 7,
        answers: &[],
        joined: &[],
        worn: &[("body_buffbone", "Chogath_Skin07_BlackHole")],
        shown: &[],
    },
    FixedLook {
        alias: "DrMundo",
        skin: 9,
        answers: &[
            (0x651f_2702, "DrMundo_Skin09_Q_01_tar"),
            (0xdae9_fa36, "DrMundo_Skin09_Q_Mis01"),
            (0x7edc_5751, "DrMundo_Skin09_Q_Bonesaw_01"),
        ],
        joined: &[],
        worn: &[],
        shown: &["Ladder", "LadderUlt"],
    },
    FixedLook {
        alias: "Vladimir",
        skin: 5,
        answers: &[
            (0xb243_b7f5, "Vladimir_Base_VladHemoPlague_BloodKing_nova"),
            (0x28be_5cee, "Vladimir_Base_VladHemoplague_BloodKing_proc"),
        ],
        joined: &[],
        worn: &[],
        shown: &[],
    },
    FixedLook {
        alias: "Jax",
        skin: 14,
        answers: &[],
        joined: &[],
        worn: &[],
        shown: &["Wings"],
    },
];

pub fn tabled_skins() -> impl Iterator<Item = (&'static str, u32)> {
    LOOKS.iter().map(|look| (look.alias, look.skin))
}

#[must_use]
pub fn fixed_look_of(alias: &str, family: &[u32]) -> Option<&'static FixedLook> {
    LOOKS
        .iter()
        .find(|look| look.alias.eq_ignore_ascii_case(alias) && family.contains(&look.skin))
}

pub fn fixed_look(
    source: &[u8],
    skin_bin: &[u8],
    look: &FixedLook,
    model: &Model<'_>,
) -> Result<Result<Vec<u8>, &'static str>, ClassicError> {
    let has = |list: &[String], name: &str| list.iter().any(|own| own.eq_ignore_ascii_case(name));
    if !look.shown.iter().all(|part| has(model.parts, part)) {
        return Ok(Err("fixed_look_part_missing"));
    }
    if !look.worn.iter().all(|(bone, _)| has(model.bones, bone)) {
        return Ok(Err("fixed_look_bone_missing"));
    }
    let mut file = parse_prop_file(skin_bin).map_err(bin_error)?;
    let Some((at, keys)) = resolver_of(&file)? else {
        return Ok(Err("no_effect_table"));
    };
    let link_to = |name: &str| {
        keys.iter()
            .find(|(_, system)| {
                model
                    .names
                    .get(system)
                    .is_some_and(|own| own.eq_ignore_ascii_case(name))
            })
            .map(|(key, system)| (*key, *system))
    };
    let mut answers = Vec::new();
    for (key, name) in look.answers {
        let Some((_, system)) = link_to(name) else {
            return Ok(Err("fixed_look_effect_missing"));
        };
        answers.push((*key, raw(FIELD_LINK, system.to_le_bytes().to_vec())));
    }
    let effects = parse_prop_file(source).map_err(bin_error)?.entries;
    for (target, sources) in look.joined {
        let systems: Vec<&PropEntry> = std::iter::once(target)
            .chain(*sources)
            .filter_map(|name| {
                let (_, system) = link_to(name)?;
                effects.iter().find(|e| e.key_hash == system)
            })
            .collect();
        if systems.len() != sources.len() + 1 {
            return Ok(Err("fixed_look_effect_missing"));
        }
        let mut joined = tree::parse_fields(&systems[0].body).map_err(bin_error)?;
        let Some(emitters) = tree::field_mut(&mut joined, h(EMITTERS)).and_then(Value::items_mut)
        else {
            return Ok(Err("fixed_look_effect_empty"));
        };
        for system in &systems[1..] {
            let fields = tree::parse_fields(&system.body).map_err(bin_error)?;
            let own = tree::field(&fields, h(EMITTERS)).and_then(Value::items);
            emitters.extend(own.unwrap_or_default().iter().cloned());
        }
        let key_hash = h(&format!("Bullet/{target}"));
        rename(&mut joined, key_hash);
        for (key, name) in look.answers {
            if name == target {
                answers.push((*key, raw(FIELD_LINK, key_hash.to_le_bytes().to_vec())));
            }
        }
        file.entries.push(PropEntry {
            class_hash: systems[0].class_hash,
            key_hash,
            body: tree::write_fields(&joined).map_err(bin_error)?,
        });
    }
    let mut worn = Vec::new();
    for (bone, name) in look.worn {
        let Some((key, _)) = link_to(name) else {
            return Ok(Err("fixed_look_effect_missing"));
        };
        worn.push(embed(
            "SkinCharacterDataProperties_CharacterIdleEffect",
            vec![
                named("effectKey", hash_value(key)),
                named("boneName", text(bone)),
            ],
        ));
    }
    let mut table = tree::parse_fields(&file.entries[at].body).map_err(bin_error)?;
    if let Some(Value::Map { entries, .. }) = tree::field_mut(&mut table, h("resourceMap")) {
        for (key, system) in answers {
            match entries.iter_mut().find(|(k, _)| k.as_u32() == Some(key)) {
                Some((_, current)) => *current = system,
                None => entries.push((hash_value(key), system)),
            }
        }
    }
    file.entries[at].body = tree::write_fields(&table).map_err(bin_error)?;
    if !worn.is_empty() {
        let Some(skin) = file
            .entries
            .iter_mut()
            .find(|e| e.class_hash == h(SKIN_CLASS))
        else {
            return Ok(Err("no_skin_object"));
        };
        let mut fields = tree::parse_fields(&skin.body).map_err(bin_error)?;
        match tree::field_mut(&mut fields, h("IdleParticlesEffects")).and_then(Value::items_mut) {
            Some(items) => items.extend(worn),
            None => tree::set_field(
                &mut fields,
                h("IdleParticlesEffects"),
                Value::List {
                    kind: FIELD_LIST,
                    element: FIELD_EMBED,
                    items: worn,
                },
            ),
        }
        skin.body = tree::write_fields(&fields).map_err(bin_error)?;
    }
    let bytes = serialize_prop_file(&file).map_err(bin_error)?;
    if look.shown.is_empty() {
        return Ok(Ok(bytes));
    }
    let shown: Vec<String> = look.shown.iter().map(|part| (*part).to_owned()).collect();
    Ok(show_at_start(&bytes, &shown)?.ok_or("no_skin_object"))
}

#[cfg(test)]
mod tests;
