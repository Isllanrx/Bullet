use std::collections::BTreeMap;

use super::*;
use crate::gear_toggle::FIELD_HASH;
use crate::variants::tests::{bin, entry, names};

const EFFECT: &str = "Chogath_Skin07_BlackHole";

fn skin() -> Vec<u8> {
    let map = Value::Map {
        key: FIELD_HASH,
        value: FIELD_LINK,
        entries: vec![(
            hash_value(h("hole")),
            raw(FIELD_LINK, h(EFFECT).to_le_bytes().to_vec()),
        )],
    };
    bin(vec![
        entry(SKIN_CLASS, 1, Vec::new()),
        entry("ResourceResolver", 2, vec![named("resourceMap", map)]),
    ])
}

fn fixed(effect: &str, bones: &[&str]) -> Result<Vec<u8>, &'static str> {
    let look = fixed_look_of("chogath", &[7]).expect("look");
    let model = Model {
        names: &BTreeMap::from([(h(EFFECT), effect.to_owned())]),
        bones: &names(bones),
        parts: &[],
        record: &[],
        clips: &Default::default(),
    };
    fixed_look(&skin(), &skin(), look, &model).expect("parses")
}

#[test]
fn a_worn_effect_joins_the_idle_effects_of_the_skin() {
    let bytes = fixed(EFFECT, &["Body_Buffbone"]).expect("worn");
    let file = parse_prop_file(&bytes).expect("bin");
    let fields = tree::parse_fields(&file.entries[0].body).expect("skin");
    let worn = tree::field(&fields, h("IdleParticlesEffects"))
        .and_then(Value::items)
        .expect("idle effects");
    assert_eq!(worn.len(), 1);
    assert_eq!(worn[0].class(), Some(0x3306_8165));
}

#[test]
fn a_look_the_skin_no_longer_holds_is_refused() {
    assert_eq!(fixed(EFFECT, &[]), Err("fixed_look_bone_missing"));
    assert_eq!(
        fixed("Chogath_Skin07_Other", &["body_buffbone"]),
        Err("fixed_look_effect_missing")
    );
    assert!(fixed_look_of("Chogath", &[1]).is_none());
}
