use std::collections::{BTreeMap, BTreeSet};

use bullet_wad::prop::tree::{Field, Value};
use bullet_wad::prop::{parse_prop_file, serialize_prop_file};

use super::super::clip_looks::{form_is, plays};
use super::super::{all_true, has_buff, not, scripts};
use super::camera_effects::yes;
use super::effect_keys::part_of;
use super::{held, hold, resolver_of};
use crate::error::ClassicError;
use crate::form_state::one_true;
use crate::gear_toggle::{bin_error, h, hash_list, hash_value, named, pointer};
use crate::vfx_markers::{FIELD_POINTER, raw, text};

mod table;

pub use table::SpecialLook;
use table::{LOOKS, Place, When};

const FIELD_U8: u8 = 3;
const FIELD_F32: u8 = 10;
const DELAYED_DRIVER: u32 = 0x14b1_201a;
const DELAY_ON: u32 = 0xdec9_0f12;
const SPELL_CAST_DRIVER: u32 = 0x9c2f_9660;
const HELD_FOR_DRIVER: u32 = 0x03b2_a48c;
const HELD_FOR_SECONDS: u32 = 0x79fa_bd67;

pub type Shown = Result<(Vec<u8>, Vec<String>), &'static str>;

pub struct Model<'a> {
    pub names: &'a BTreeMap<u32, String>,
    pub bones: &'a [String],
    pub parts: &'a [String],
    pub record: &'a [u8],
    pub clips: &'a BTreeSet<u32>,
}

pub fn tabled_skins() -> impl Iterator<Item = (&'static str, u32)> {
    LOOKS.iter().map(|look| (look.alias, look.skin))
}

#[must_use]
pub fn special_looks_of(alias: &str, family: &[u32]) -> Vec<&'static SpecialLook> {
    LOOKS
        .iter()
        .filter(|look| look.alias.eq_ignore_ascii_case(alias) && family.contains(&look.skin))
        .collect()
}

fn driver(class: u32, fields: Vec<Field>) -> Value {
    Value::Struct {
        kind: FIELD_POINTER,
        class,
        fields,
    }
}

fn parts(names: &[&str]) -> Value {
    hash_list(&names.iter().map(|name| h(name)).collect::<Vec<_>>())
}

fn number(value: f32) -> Value {
    raw(FIELD_F32, value.to_le_bytes().to_vec())
}

fn condition(when: &When) -> Value {
    match when {
        When::AnyBuff(buffs) => one_true(buffs.iter().map(|buff| has_buff(buff)).collect()),
        When::WithoutBuff(buff) => not(has_buff(buff)),
        When::SpellCast { slot, seconds } => driver(
            HELD_FOR_DRIVER,
            vec![
                Field {
                    name: HELD_FOR_SECONDS,
                    value: number(*seconds),
                },
                named(
                    "mDriver",
                    driver(
                        SPELL_CAST_DRIVER,
                        vec![named("SpellSlot", raw(FIELD_U8, vec![*slot]))],
                    ),
                ),
            ],
        ),
        When::SpellLearned(slot) => pointer(
            "LearnedSpellDynamicMaterialBoolDriver",
            vec![named("mSlot", raw(FIELD_U8, vec![*slot]))],
        ),
        When::ClipPlays(clip) => plays(&[*clip]),
        When::PlayingWithout { clips, without } => {
            all_true(vec![plays(clips), not(plays(without))])
        }
        When::Form(form) => form_is(*form),
        When::FormWithBuff { form, buff, after } => driver(
            DELAYED_DRIVER,
            vec![
                Field {
                    name: DELAY_ON,
                    value: number(*after),
                },
                named("mDriver", all_true(vec![form_is(*form), has_buff(buff)])),
            ],
        ),
        When::Stacks {
            script,
            at_least,
            while_part_shows,
        } => {
            let counted = pointer(
                "BuffCounterDynamicMaterialFloatDriver",
                vec![named("mScriptName", text(script))],
            );
            let least = pointer(
                "FloatLiteralMaterialDriver",
                vec![named("mValue", number(*at_least))],
            );
            let mut all = vec![pointer(
                "FloatComparisonMaterialDriver",
                vec![named("mValueA", counted), named("mValueB", least)],
            )];
            all.extend(while_part_shows.map(|part| {
                pointer(
                    "SubmeshVisibilityBoolDriver",
                    vec![named("Submeshes", parts(&[part]))],
                )
            }));
            all_true(all)
        }
    }
}

fn missing_from_model(
    look: &SpecialLook,
    model: &Model<'_>,
) -> Result<Option<&'static str>, ClassicError> {
    let part_shows = match &look.when {
        When::Stacks {
            while_part_shows, ..
        } => *while_part_shows,
        _ => None,
    };
    let mut named_parts = look
        .shows
        .iter()
        .chain(look.hides)
        .chain(look.rest_hides)
        .copied()
        .chain(part_shows);
    if !named_parts.all(|part| model.parts.iter().any(|own| own.eq_ignore_ascii_case(part))) {
        return Ok(Some("special_look_part_missing"));
    }
    let played = match &look.when {
        When::ClipPlays(clip) => vec![*clip],
        When::PlayingWithout { clips, without } => [*clips, *without].concat(),
        _ => Vec::new(),
    };
    if !played.iter().all(|clip| model.clips.contains(clip)) {
        return Ok(Some("special_look_clip_missing"));
    }
    let buffs = match &look.when {
        When::AnyBuff(buffs) => *buffs,
        When::WithoutBuff(buff) | When::FormWithBuff { buff, .. } => std::slice::from_ref(buff),
        When::Stacks { script, .. } => std::slice::from_ref(script),
        _ => return Ok(None),
    };
    let declared = matches!(look.when, When::AnyBuff(_) | When::WithoutBuff(_));
    let known = scripts(model.record)?;
    let all_known = buffs.iter().all(|buff| {
        known
            .iter()
            .any(|s| (s.buff || !declared) && s.name.eq_ignore_ascii_case(buff))
    });
    Ok((!all_known).then_some("special_look_state_missing"))
}

pub fn special_look(
    skin_bin: &[u8],
    look: &SpecialLook,
    model: &Model<'_>,
) -> Result<Shown, ClassicError> {
    if let Some(reason) = missing_from_model(look, model)? {
        return Ok(Err(reason));
    }
    let mut file = parse_prop_file(skin_bin).map_err(bin_error)?;
    let Some((_, keys)) = resolver_of(&file)? else {
        return Ok(Err("no_effect_table"));
    };
    let own = format!("{}_skin", look.alias).to_ascii_lowercase();
    let mut effects: Vec<Vec<Field>> = Vec::new();
    let mut names = BTreeSet::new();
    let mut on_screen = false;
    for (wanted, place) in look.effects {
        let mut found = keys.iter().filter_map(|(key, system)| {
            let name = model.names.get(system)?;
            (name.to_ascii_lowercase().starts_with(&own)
                && part_of(name).as_deref() == Some(*wanted))
            .then_some((*key, *system, name))
        });
        let Some((key, system, name)) = found.next() else {
            return Ok(Err("special_look_effect_missing"));
        };
        if found.any(|(_, other, _)| other != system) {
            return Ok(Err("special_look_effect_ambiguous"));
        }
        names.insert(name.clone());
        match place {
            Place::Screen => {
                on_screen = true;
                effects.push(vec![
                    named("effectKey", hash_value(key)),
                    yes("ShowToOwnerOnly"),
                    yes("AttachToCamera"),
                ]);
            }
            Place::Bones(bones) => {
                for bone in *bones {
                    if !model.bones.iter().any(|b| b.eq_ignore_ascii_case(bone)) {
                        return Ok(Err("special_look_bone_missing"));
                    }
                    effects.push(vec![
                        named("boneName", text(bone)),
                        named("effectKey", hash_value(key)),
                    ]);
                }
            }
        }
    }
    let mut state = if effects.is_empty() {
        vec![named("OwnerCondition", condition(&look.when))]
    } else {
        held(condition(&look.when), effects)
    };
    if on_screen {
        state.push(yes("ForceRenderVfx"));
    }
    if !look.shows.is_empty() {
        state.push(named("SubmeshesToShow", parts(look.shows)));
    }
    if !look.hides.is_empty() {
        state.push(named("SubmeshesToHide", parts(look.hides)));
    }
    let mut conditions = vec![state];
    if !look.rest_hides.is_empty() {
        conditions.push(vec![
            named("OwnerCondition", not(condition(&look.when))),
            named("SubmeshesToHide", parts(look.rest_hides)),
        ]);
    }
    if !hold(&mut file, conditions)? {
        return Ok(Err("no_skin_object"));
    }
    Ok(Ok((
        serialize_prop_file(&file).map_err(bin_error)?,
        names.into_iter().collect(),
    )))
}

#[cfg(test)]
mod tests;
