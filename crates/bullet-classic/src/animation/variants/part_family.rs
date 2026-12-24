use std::collections::{BTreeMap, BTreeSet};

use bullet_wad::prop::tree::{self, Value};
use bullet_wad::prop::{parse_prop_file, serialize_prop_file};

use super::{SpellState, add_conditions, has_buff};
use crate::error::ClassicError;
use crate::gear_toggle::{bin_error, h, named, pointer};
use crate::vfx_markers::FIELD_LIST2;

const SKIN_CLASS: &str = "SkinCharacterDataProperties";
const BODY: &str = "body";
const MIN_PART_NAME: usize = 3;
const MIN_PAIRS: usize = 2;
const ULTIMATE_SLOT: usize = 3;
const SHOW_LISTS: [&str; 3] = [
    "mShowSubmeshList",
    "SubmeshesToShow",
    "mCharacterSubmeshesToShow",
];

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Affix {
    Prefix(String),
    Suffix(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartFamily {
    pub skin: Vec<u8>,
    pub buff: String,
    pub show: Vec<String>,
    pub hide: Vec<String>,
}

fn collect_shown(value: &Value, out: &mut BTreeSet<u32>) {
    match value {
        Value::Struct { fields, .. } => fields.iter().for_each(|field| {
            if SHOW_LISTS.iter().any(|name| h(name) == field.name) {
                out.extend(
                    field
                        .value
                        .items()
                        .unwrap_or_default()
                        .iter()
                        .filter_map(Value::as_u32),
                );
            }
            collect_shown(&field.value, out);
        }),
        Value::List { items, .. } => items.iter().for_each(|item| collect_shown(item, out)),
        Value::Map { entries, .. } => entries.iter().for_each(|(_, v)| collect_shown(v, out)),
        Value::Optional {
            value: Some(inner), ..
        } => collect_shown(inner, out),
        Value::Raw { .. } | Value::Optional { value: None, .. } => {}
    }
}

pub fn shown_parts(bin: &[u8]) -> Result<BTreeSet<u32>, ClassicError> {
    let mut out = BTreeSet::new();
    for entry in &parse_prop_file(bin).map_err(bin_error)?.entries {
        let fields = tree::parse_fields(&entry.body).map_err(bin_error)?;
        let object = Value::Struct {
            kind: crate::vfx_markers::FIELD_POINTER,
            class: entry.class_hash,
            fields,
        };
        collect_shown(&object, &mut out);
    }
    Ok(out)
}

fn plain(name: &str) -> String {
    let stem = name
        .len()
        .checked_sub(4)
        .filter(|at| {
            name.get(*at..)
                .is_some_and(|end| end.eq_ignore_ascii_case("_mat"))
        })
        .and_then(|at| name.get(..at))
        .unwrap_or(name);
    stem.replace('_', "")
}

fn affix_of(variant: &str, part: &str) -> Option<Affix> {
    let (long, short) = (variant.to_ascii_lowercase(), part.to_ascii_lowercase());
    if short.len() < MIN_PART_NAME || long.len() <= short.len() || !long.is_ascii() {
        return None;
    }
    let extra = long.len() - short.len();
    if long.ends_with(&short) {
        return Some(Affix::Prefix(variant[..extra].to_owned()));
    }
    long.starts_with(&short)
        .then(|| Affix::Suffix(variant[short.len()..].to_owned()))
}

fn carries(name: &str, affix: &Affix) -> bool {
    match affix {
        Affix::Prefix(text) => name.starts_with(text.as_str()),
        Affix::Suffix(text) => name.ends_with(text.as_str()),
    }
}

fn hashes(names: &[String]) -> Value {
    Value::List {
        kind: FIELD_LIST2,
        element: crate::gear_toggle::FIELD_HASH,
        items: names
            .iter()
            .map(|name| crate::gear_toggle::hash_value(h(name)))
            .collect(),
    }
}

pub fn part_family(
    skin_bin: &[u8],
    parts: &[String],
    hidden_at_start: &str,
    shown: &BTreeSet<u32>,
    states: &[SpellState],
) -> Result<Result<PartFamily, &'static str>, ClassicError> {
    let hidden: BTreeSet<String> = hidden_at_start
        .split([' ', ',', '\t'])
        .filter(|name| !name.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    let (concealed, visible): (Vec<&String>, Vec<&String>) = parts
        .iter()
        .partition(|name| hidden.contains(&name.to_ascii_lowercase()));
    let unshown: Vec<&String> = concealed
        .into_iter()
        .filter(|name| !shown.contains(&h(name)))
        .collect();
    let mut families: BTreeMap<Affix, BTreeSet<&String>> = BTreeMap::new();
    for variant in &unshown {
        for part in &visible {
            if let Some(affix) = affix_of(&plain(variant), &plain(part)) {
                families.entry(affix).or_default().insert(part);
            }
        }
    }
    families.retain(|_, replaced| {
        replaced.len() >= MIN_PAIRS
            && replaced
                .iter()
                .any(|part| plain(part).eq_ignore_ascii_case(BODY))
    });
    let mut found = families.into_iter();
    let (Some((affix, replaced)), None) = (found.next(), found.next()) else {
        return Ok(Err("no_second_look"));
    };
    let Some(state) = states
        .iter()
        .find(|state| state.slot == ULTIMATE_SLOT && state.has_buff)
    else {
        return Ok(Err("second_look_state_unknown"));
    };
    let show: Vec<String> = unshown
        .into_iter()
        .filter(|name| carries(&plain(name), &affix))
        .cloned()
        .collect();
    let hide: Vec<String> = match affix {
        Affix::Prefix(_) => visible.into_iter().cloned().collect(),
        Affix::Suffix(_) => replaced.into_iter().cloned().collect(),
    };
    let mut file = parse_prop_file(skin_bin).map_err(bin_error)?;
    let Some(entry) = file
        .entries
        .iter_mut()
        .find(|e| e.class_hash == h(SKIN_CLASS))
    else {
        return Ok(Err("no_skin_object"));
    };
    let mut fields = tree::parse_fields(&entry.body).map_err(bin_error)?;
    add_conditions(
        &mut fields,
        vec![pointer(
            "PersistentEffectConditionData",
            vec![
                named("OwnerCondition", has_buff(&state.script)),
                named("SubmeshesToShow", hashes(&show)),
                named("SubmeshesToHide", hashes(&hide)),
            ],
        )],
    );
    entry.body = tree::write_fields(&fields).map_err(bin_error)?;
    Ok(Ok(PartFamily {
        skin: serialize_prop_file(&file).map_err(bin_error)?,
        buff: state.script.clone(),
        show,
        hide,
    }))
}
