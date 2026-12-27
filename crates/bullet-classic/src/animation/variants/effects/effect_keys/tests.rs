use bullet_wad::prop::tree::Value;

use super::*;
use crate::gear_toggle::{FIELD_HASH, hash_value, named};
use crate::variants::tests::{bin, entry};
use crate::vfx_markers::text;

fn look(systems: &[&str], keys: &[(&str, &str)]) -> Vec<u8> {
    let entries = keys
        .iter()
        .map(|(key, name)| {
            let system = if name.is_empty() { 0 } else { h(name) };
            (
                hash_value(h(key)),
                raw(FIELD_LINK, system.to_le_bytes().to_vec()),
            )
        })
        .collect();
    let map = Value::Map {
        key: FIELD_HASH,
        value: FIELD_LINK,
        entries,
    };
    let mut entries = vec![entry(
        "ResourceResolver",
        2,
        vec![named("resourceMap", map)],
    )];
    entries.extend(systems.iter().map(|name| {
        entry(
            "VfxSystemDefinitionData",
            h(name),
            vec![named("particleName", text(name))],
        )
    }));
    bin(entries)
}

fn record(keys: &[&str]) -> Vec<u8> {
    let fields = keys
        .iter()
        .map(|key| named(key, hash_value(h(key))))
        .collect();
    bin(vec![entry(SPELL_CLASS, 7, fields)])
}

fn repaired(skin: &[u8], default: &[u8], record: &[u8]) -> Result<Vec<String>, &'static str> {
    let linked = |bin: &[u8], wanted: &BTreeSet<u32>| {
        system_names(&parse_prop_file(bin).expect("bin"), wanted)
    };
    let repair = effect_keys(skin, skin, default, record, &linked).expect("parses")?;
    let file = parse_prop_file(&repair.skin).expect("bin");
    let (_, keys) = resolver_of(&file).expect("table").expect("keys");
    for (_, name) in &repair.effects {
        assert!(keys.values().filter(|system| **system == h(name)).count() >= 2);
    }
    Ok(repair.effects.into_iter().map(|(_, name)| name).collect())
}

#[test]
fn an_emptied_effect_comes_back_when_one_spell_names_both_keys() {
    let default = look(&["Abc_Base_W_beam"], &[("beam", "Abc_Base_W_beam")]);
    let skin = look(
        &["Abc_Skin03_W_Beam", "Abc_Skin03_W_beam_Idle"],
        &[
            ("beam", ""),
            ("beam_new", "Abc_Skin03_W_Beam"),
            ("idle", "Abc_Skin03_W_beam_Idle"),
        ],
    );
    let both = record(&["beam", "beam_new", "idle"]);
    assert_eq!(
        repaired(&skin, &default, &both),
        Ok(vec!["Abc_Skin03_W_Beam".to_owned()])
    );
    for spells in [record(&["beam_new"]), record(&["beam"]), record(&[])] {
        assert_eq!(
            repaired(&skin, &default, &spells),
            Err("no_effect_key_to_repair")
        );
    }
}

#[test]
fn an_emptied_effect_with_two_longer_names_stays_empty() {
    let default = look(&["Abc_Base_W_beam"], &[("beam", "Abc_Base_W_beam")]);
    let one = look(
        &["Abc_Skin03_W_beam_A"],
        &[("beam", ""), ("a", "Abc_Skin03_W_beam_A")],
    );
    let two = look(
        &["Abc_Skin03_W_beam_A", "Abc_Skin03_W_beam_B"],
        &[
            ("beam", ""),
            ("a", "Abc_Skin03_W_beam_A"),
            ("b", "Abc_Skin03_W_beam_B"),
        ],
    );
    let spells = record(&["beam", "a", "b"]);
    assert_eq!(
        repaired(&one, &default, &spells),
        Ok(vec!["Abc_Skin03_W_beam_A".to_owned()])
    );
    assert_eq!(
        repaired(&two, &default, &spells),
        Err("no_effect_key_to_repair")
    );
}

#[test]
fn the_player_sees_the_effect_made_for_the_owner() {
    let default = look(&["Abc_Base_R_Cone"], &[("cone", "Abc_Base_R_Cone")]);
    let skin = look(
        &["Abc_Skin03_R_Cone_ally", "Abc_Skin03_R_Cone_Self"],
        &[
            ("cone", "Abc_Skin03_R_Cone_ally"),
            ("cone_own", "Abc_Skin03_R_Cone_Self"),
        ],
    );
    assert_eq!(
        repaired(&skin, &default, &record(&[])),
        Ok(vec!["Abc_Skin03_R_Cone_Self".to_owned()])
    );
    let plain = look(
        &["Abc_Skin03_R_Cone_ally"],
        &[("cone", "Abc_Skin03_R_Cone_ally")],
    );
    assert_eq!(
        repaired(&plain, &default, &record(&[])),
        Err("no_effect_key_to_repair")
    );
}
