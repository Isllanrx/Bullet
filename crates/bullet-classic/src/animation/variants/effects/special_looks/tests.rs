use bullet_wad::prop::tree;

use super::*;
use crate::gear_toggle::FIELD_HASH;
use crate::variants::tests::{bin, entry, names};
use crate::vfx_markers::FIELD_LINK;

const EFFECT: &str = "Evelynn_Skin08_E_Buf";

fn skin() -> Vec<u8> {
    let map = Value::Map {
        key: FIELD_HASH,
        value: FIELD_LINK,
        entries: vec![(
            hash_value(h("buf")),
            raw(FIELD_LINK, h(EFFECT).to_le_bytes().to_vec()),
        )],
    };
    bin(vec![
        entry("SkinCharacterDataProperties", 1, Vec::new()),
        entry("ResourceResolver", 2, vec![named("resourceMap", map)]),
    ])
}

fn record(buff: bool) -> Vec<u8> {
    let mut fields = vec![named("mScriptName", text("EvelynnE"))];
    if buff {
        fields.push(named("mBuff", pointer("BuffData", Vec::new())));
    }
    bin(vec![entry("SpellObject", 3, fields)])
}

fn shown(effect: &str, bones: &[&str], buff: bool) -> Result<Vec<u8>, &'static str> {
    let looks = special_looks_of("evelynn", &[8, 7]);
    let look = looks.first().expect("a chroma follows its skin");
    let model = Model {
        names: &BTreeMap::from([(h(EFFECT), effect.to_owned())]),
        bones: &names(bones),
        parts: &[],
        record: &record(buff),
    };
    special_look(&skin(), look, &model)
        .expect("parses")
        .map(|(skin, _)| skin)
}

#[test]
fn a_special_look_plays_on_its_bones_while_its_state_lasts() {
    let bytes = shown(EFFECT, &["l_tailclaw_skn", "R_TailClaw_SKN"], true).expect("shown");
    let file = parse_prop_file(&bytes).expect("bin");
    let fields = tree::parse_fields(&file.entries[0].body).expect("skin");
    let held = tree::field(&fields, h("PersistentEffectConditions"))
        .and_then(Value::items)
        .expect("conditions");
    assert_eq!(held.len(), 1);
    let effects = held[0]
        .fields()
        .and_then(|fields| tree::field(fields, h("PersistentVfxs")))
        .and_then(Value::items)
        .expect("effects");
    assert_eq!(effects.len(), 2);
}

#[test]
fn a_special_look_the_installed_game_no_longer_matches_is_refused() {
    let both = ["L_TailClaw_SKN", "R_TailClaw_SKN"];
    assert_eq!(
        shown(EFFECT, &both, false),
        Err("special_look_state_missing")
    );
    assert_eq!(
        shown(EFFECT, &both[..1], true),
        Err("special_look_bone_missing")
    );
    assert_eq!(
        shown("Evelynn_Base_E_Buf", &both, true),
        Err("special_look_effect_missing")
    );
    assert!(special_looks_of("Evelynn", &[1]).is_empty());
    assert!(special_looks_of("Ahri", &[7]).is_empty());
}
