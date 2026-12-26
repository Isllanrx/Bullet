use bullet_wad::prop::parse_prop_file;
use bullet_wad::prop::tree::{self, Value};

use crate::error::ClassicError;
use crate::form_state::one_true;
use crate::gear_toggle::{bin_error, h, hash_list, named, pointer};
use crate::vfx_markers::{FIELD_LIST, FIELD_LIST2, FIELD_POINTER, raw_text, text};

pub mod clip_family;
pub mod clip_looks;
pub mod effects;
pub mod part_family;

const MIN_STATE_NAME: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpellState {
    pub slot: usize,
    pub script: String,
    pub has_buff: bool,
    pub empowered: Vec<String>,
}

struct Script {
    name: String,
    buff: bool,
}

fn scripts(record: &[u8]) -> Result<Vec<Script>, ClassicError> {
    let file = parse_prop_file(record).map_err(bin_error)?;
    let mut out = Vec::new();
    for entry in &file.entries {
        let fields = tree::parse_fields(&entry.body).map_err(bin_error)?;
        let Some(name) = tree::field(&fields, h("mScriptName")).and_then(raw_text) else {
            continue;
        };
        let buff = tree::field(&fields, h("mBuff"))
            .and_then(Value::class)
            .is_some_and(|class| class != 0);
        out.push(Script { name, buff });
    }
    Ok(out)
}

fn strip_prefix<'a>(name: &'a str, prefix: &str) -> Option<&'a str> {
    name.get(..prefix.len())
        .filter(|head| head.eq_ignore_ascii_case(prefix))
        .and_then(|_| name.get(prefix.len()..))
}

fn empowered(scripts: &[Script], alias: &str, spell: &str) -> Vec<String> {
    let endings: Vec<&str> = scripts
        .iter()
        .filter_map(|s| strip_prefix(&s.name, spell))
        .collect();
    let states: Vec<&str> = scripts
        .iter()
        .filter(|s| s.buff && strip_prefix(&s.name, spell).is_none())
        .filter(|s| {
            strip_prefix(&s.name, alias)
                .and_then(|state| state.strip_suffix("Buff"))
                .is_some_and(|state| {
                    state.len() >= MIN_STATE_NAME && endings.iter().any(|end| end.ends_with(state))
                })
        })
        .map(|s| s.name.as_str())
        .collect();
    let [state] = states.as_slice() else {
        return Vec::new();
    };
    let mut out = vec![(*state).to_owned()];
    out.extend(state_with_its_own_attack(scripts, alias));
    out
}

fn state_with_its_own_attack(scripts: &[Script], alias: &str) -> Option<String> {
    let mut states = scripts.iter().filter(|state| {
        state.buff
            && strip_prefix(&state.name, alias).is_some_and(|rest| rest.len() >= MIN_STATE_NAME)
            && scripts.iter().any(|attack| {
                !attack.buff
                    && strip_prefix(&attack.name, &state.name)
                        .is_some_and(|end| end.eq_ignore_ascii_case("Attack"))
            })
    });
    let state = states.next()?;
    states.next().is_none().then(|| state.name.clone())
}

pub fn spell_states(record: &[u8], alias: &str) -> Result<Vec<SpellState>, ClassicError> {
    let scripts = scripts(record)?;
    Ok(crate::clip_alias::spell_names(record)
        .into_iter()
        .take(4)
        .enumerate()
        .map(|(slot, script)| SpellState {
            slot,
            has_buff: scripts
                .iter()
                .any(|s| s.buff && s.name.eq_ignore_ascii_case(&script)),
            empowered: empowered(&scripts, alias, &script),
            script,
        })
        .collect())
}

fn has_buff(script: &str) -> Value {
    pointer(
        "HasBuffDynamicMaterialBoolDriver",
        vec![named("mScriptName", text(script))],
    )
}

fn spell_lasts(state: &SpellState) -> Value {
    let clip = h(&format!("Spell{}", state.slot + 1));
    one_true(vec![
        has_buff(&state.script),
        pointer(
            "IsAnimationPlayingDynamicMaterialBoolDriver",
            vec![named("mAnimationNames", hash_list(&[clip]))],
        ),
    ])
}

fn not(driver: Value) -> Value {
    pointer("NotMaterialDriver", vec![named("mDriver", driver)])
}

fn all_true(items: Vec<Value>) -> Value {
    pointer(
        "AllTrueMaterialDriver",
        vec![named(
            "mDrivers",
            Value::List {
                kind: FIELD_LIST,
                element: FIELD_POINTER,
                items,
            },
        )],
    )
}

fn add_conditions(skin: &mut Vec<tree::Field>, conditions: Vec<Value>) {
    match tree::field_mut(skin, h("PersistentEffectConditions")).and_then(Value::items_mut) {
        Some(items) => items.extend(conditions),
        None => tree::set_field(
            skin,
            h("PersistentEffectConditions"),
            Value::List {
                kind: FIELD_LIST2,
                element: FIELD_POINTER,
                items: conditions,
            },
        ),
    }
}

#[cfg(test)]
mod tests;
