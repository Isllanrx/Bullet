use bullet_wad::prop::tree::{self, Field, Value};

use super::table::Rework;
use super::{FIELD_BOOL, number};
use crate::gear_toggle::{FIELD_HASH, h, hash_value, named, pointer};
use crate::vfx_markers::{FIELD_EMBED, FIELD_LIST, embed, raw, text};

const EVENT_PLAIN: u32 = 0xd91e_32ee;

fn plain_event(fields: Vec<Field>) -> Vec<Field> {
    let mut all = vec![Field {
        name: EVENT_PLAIN,
        value: raw(FIELD_BOOL, vec![0]),
    }];
    all.extend(fields);
    all
}

pub(super) fn reworked(usual: &Value, rework: &Rework) -> Option<Value> {
    let mut clip = usual.clone();
    let fields = clip.fields_mut()?;
    if let Some(tick) = rework.tick {
        tree::set_field(fields, h("mTickDuration"), number(tick));
    }
    if tree::field(fields, h("mEventDataMap")).is_none() {
        let events = Value::Map {
            key: FIELD_HASH,
            value: crate::vfx_markers::FIELD_POINTER,
            entries: Vec::new(),
        };
        tree::set_field(fields, h("mEventDataMap"), events);
    }
    let Some(Value::Map { entries, .. }) = tree::field_mut(fields, h("mEventDataMap")) else {
        return None;
    };
    for (event, start) in rework.starts {
        let (_, data) = entries
            .iter_mut()
            .find(|(key, _)| key.as_u32() == Some(*event))?;
        tree::set_field(data.fields_mut()?, h("mStartFrame"), number(*start));
    }
    let added = rework
        .sounds
        .iter()
        .map(|(event, sound)| {
            let fields = plain_event(vec![named("mSoundName", text(sound))]);
            (*event, pointer("SoundEventData", fields))
        })
        .chain(rework.effects.iter().map(|(event, effect, bone)| {
            let at_bone = Value::List {
                kind: FIELD_LIST,
                element: FIELD_EMBED,
                items: vec![embed(
                    "ParticleEventDataPair",
                    vec![named("mBoneName", hash_value(*bone))],
                )],
            };
            let fields = plain_event(vec![
                named("mEffectKey", hash_value(*effect)),
                named("mParticleEventDataPairList", at_bone),
            ]);
            (*event, pointer("ParticleEventData", fields))
        }));
    for (event, data) in added {
        if !entries.iter().any(|(key, _)| key.as_u32() == Some(event)) {
            entries.push((hash_value(event), data));
        }
    }
    Some(clip)
}
