use std::collections::{BTreeMap, BTreeSet};

use bullet_wad::prop::tree::{self, Field, Value};
use bullet_wad::prop::{parse_prop_file, serialize_prop_file};

use super::clip_family::{conditional, while_buff, while_true};
use super::{all_true, has_buff, not, scripts};
use crate::clip_alias::clip_entries;
use crate::error::ClassicError;
use crate::form_state::one_true;
use crate::gear_toggle::{
    bin_error, clip_at, clip_refs, h, hash_list, hash_value, named, pointer, rename_refs,
};
use crate::vfx_markers::{FIELD_EMBED, FIELD_LIST, FIELD_POINTER, raw};

mod rework;
mod table;

use rework::reworked;
pub use table::ClipLook;
use table::{LOOKS, Plays, When};

const FIELD_BOOL: u8 = 1;
const FIELD_U8: u8 = 3;
const FIELD_F32: u8 = 10;
const FORM_DRIVER: u32 = 0x721e_afde;
const FORM_NUMBER: u32 = 0xfcbc_e201;
const DELAYED_DRIVER: u32 = 0x14b1_201a;
const DELAY_OFF: u32 = 0x1a96_c224;
const ATTACK_DRIVER: u32 = 0x0f9d_c1cd;
const SPELL_CAST_DRIVER: u32 = 0x9c2f_9660;
const SPEED_UPDATER: u32 = 0x3c38_f0fa;
const BY_VALUE_CLIP: u32 = 0x8ebb_e9e2;
const BY_VALUE_CLIPS: u32 = 0x2329_eec5;
const BY_VALUE_PAIR: u32 = 0x63e4_8060;
const BY_VALUE_NAME: u32 = 0xca2b_847d;
const CHANGE_MID_PLAY: [u32; 2] = [0x31db_4e6a, 0x4628_a916];

pub fn tabled_skins() -> impl Iterator<Item = (&'static str, u32)> {
    LOOKS.iter().map(|look| (look.alias, look.skin))
}

#[must_use]
pub fn clip_looks_of(alias: &str, family: &[u32]) -> Vec<&'static ClipLook> {
    LOOKS
        .iter()
        .filter(|look| look.alias.eq_ignore_ascii_case(alias) && family.contains(&look.skin))
        .collect()
}

fn object(kind: u8, class: u32, fields: Vec<Field>) -> Value {
    Value::Struct {
        kind,
        class,
        fields,
    }
}

fn plain(name: u32, value: Value) -> Field {
    Field { name, value }
}

fn number(value: f32) -> Value {
    raw(FIELD_F32, value.to_le_bytes().to_vec())
}

pub(super) fn form_is(form: u8) -> Value {
    let form = plain(FORM_NUMBER, raw(FIELD_U8, vec![form]));
    object(FIELD_POINTER, FORM_DRIVER, vec![form])
}

pub(super) fn plays(clips: &[u32]) -> Value {
    pointer(
        "IsAnimationPlayingDynamicMaterialBoolDriver",
        vec![named("mAnimationNames", hash_list(clips))],
    )
}

fn updater(when: &When) -> Value {
    match when {
        When::Buff(buff) => while_buff(buff),
        When::Homeguard => pointer("IsHomeguardParametricUpdater", Vec::new()),
        When::Form(form) => while_true(form_is(*form)),
        When::Playing(clips) => while_true(plays(clips)),
        When::BuffUnlessPlaying {
            buff,
            clips,
            unless,
        } => while_true(all_true(vec![
            has_buff(buff),
            one_true(vec![not(plays(clips)), plays(&[*unless])]),
        ])),
        When::Always => while_true(all_true(Vec::new())),
        When::JustCast { seconds } => {
            let mut causes = vec![object(FIELD_POINTER, ATTACK_DRIVER, Vec::new())];
            causes.extend((0..4).map(|slot| {
                let slot = named("SpellSlot", raw(FIELD_U8, vec![slot]));
                object(FIELD_POINTER, SPELL_CAST_DRIVER, vec![slot])
            }));
            while_true(object(
                FIELD_POINTER,
                DELAYED_DRIVER,
                vec![
                    plain(DELAY_OFF, number(*seconds)),
                    named("mDriver", one_true(causes)),
                ],
            ))
        }
    }
}

fn faster_after(usual: u32, speed: f32, fast: u32) -> Value {
    let slow = object(
        FIELD_EMBED,
        BY_VALUE_PAIR,
        vec![plain(BY_VALUE_NAME, hash_value(usual))],
    );
    let fast = object(
        FIELD_EMBED,
        BY_VALUE_PAIR,
        vec![
            named("mValue", number(speed)),
            plain(BY_VALUE_NAME, hash_value(fast)),
        ],
    );
    object(
        FIELD_POINTER,
        BY_VALUE_CLIP,
        vec![
            named("Updater", object(FIELD_POINTER, SPEED_UPDATER, Vec::new())),
            plain(
                BY_VALUE_CLIPS,
                Value::List {
                    kind: FIELD_LIST,
                    element: FIELD_EMBED,
                    items: vec![slow, fast],
                },
            ),
            plain(CHANGE_MID_PLAY[1], raw(FIELD_BOOL, vec![1])),
        ],
    )
}

pub fn clip_looks(
    graph_bin: &[u8],
    graph_key: u32,
    record: &[u8],
    looks: &[&ClipLook],
) -> Result<Result<Vec<u8>, &'static str>, ClassicError> {
    let known = scripts(record)?;
    let mut file = parse_prop_file(graph_bin).map_err(bin_error)?;
    let Some(at) = file.entries.iter().position(|e| e.key_hash == graph_key) else {
        return Ok(Err("no_graph"));
    };
    let mut graph = tree::parse_fields(&file.entries[at].body).map_err(bin_error)?;
    let Some(entries) = clip_entries(&mut graph) else {
        return Ok(Err("no_clips"));
    };
    let present: BTreeSet<u32> = entries.iter().filter_map(|(k, _)| k.as_u32()).collect();
    for (step, look) in looks.iter().enumerate() {
        if let When::Buff(buff) | When::BuffUnlessPlaying { buff, .. } = look.when
            && !known.iter().any(|s| s.name.eq_ignore_ascii_case(buff))
        {
            return Ok(Err("clip_look_state_missing"));
        }
        for change in look.changes {
            let needed = [&change.during, &change.otherwise]
                .into_iter()
                .filter_map(|plays| match plays {
                    Plays::Usual | Plays::Reworked(_) => None,
                    Plays::Clip(clip)
                    | Plays::UsualAfter(clip)
                    | Plays::UsualUntilSpeed(_, clip) => Some(*clip),
                });
            if !needed.chain([change.clip]).all(|c| present.contains(&c)) {
                return Ok(Err("clip_look_clip_missing"));
            }
            let Some(at) = clip_at(entries, change.clip) else {
                return Ok(Err("clip_look_clip_missing"));
            };
            if let (When::Always, Plays::Reworked(rework)) = (&look.when, &change.during) {
                let Some(clip) = reworked(&entries[at].1, rework) else {
                    return Ok(Err("clip_look_event_missing"));
                };
                entries[at].1 = clip;
                continue;
            }
            let own = match &change.during {
                Plays::Reworked(rework) => match reworked(&entries[at].1, rework) {
                    Some(clip) => Some(clip),
                    None => return Ok(Err("clip_look_event_missing")),
                },
                _ => None,
            };
            let kept = h(&format!("Bullet/Look{step}_{:08x}", change.clip));
            let mut target = |plays: &Plays| match plays {
                Plays::Usual => kept,
                Plays::Clip(clip) => *clip,
                Plays::UsualAfter(first) => {
                    let both = h(&format!("Bullet/After{step}_{:08x}", change.clip));
                    let order = pointer(
                        "SequencerClipData",
                        vec![named("mClipNameList", hash_list(&[*first, kept]))],
                    );
                    entries.push((hash_value(both), order));
                    both
                }
                Plays::Reworked(_) => {
                    let changed = h(&format!("Bullet/Own{step}_{:08x}", change.clip));
                    entries.extend(own.clone().map(|clip| (hash_value(changed), clip)));
                    changed
                }
                Plays::UsualUntilSpeed(speed, fast) => {
                    let by_speed = h(&format!("Bullet/Speed{step}_{:08x}", change.clip));
                    entries.push((hash_value(by_speed), faster_after(kept, *speed, *fast)));
                    by_speed
                }
            };
            let (during, otherwise) = (target(&change.during), target(&change.otherwise));
            let mut chosen = conditional(updater(&look.when), during, otherwise);
            if look.mid_play
                && let Some(fields) = chosen.fields_mut()
            {
                fields.extend(CHANGE_MID_PLAY.map(|flag| plain(flag, raw(FIELD_BOOL, vec![1]))));
            }
            let mut led_to = Vec::new();
            for (key, clip) in entries.iter() {
                if [during, otherwise]
                    .into_iter()
                    .any(|c| key.as_u32() == Some(c))
                {
                    clip_refs(clip, &mut led_to);
                }
            }
            if led_to.contains(&change.clip) {
                let renames = BTreeMap::from([(change.clip, kept)]);
                for (_, clip) in entries.iter_mut() {
                    rename_refs(clip, &renames);
                }
            }
            let original = std::mem::replace(&mut entries[at].1, chosen);
            entries.push((hash_value(kept), original));
        }
    }
    file.entries[at].body = tree::write_fields(&graph).map_err(bin_error)?;
    Ok(Ok(serialize_prop_file(&file).map_err(bin_error)?))
}

#[cfg(test)]
mod tests;
