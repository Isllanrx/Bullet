use bullet_wad::prop::parse_prop_file;
use bullet_wad::prop::tree;

use super::super::SpellState;
use super::super::tests::{bin, entry, names, states};
use super::bone_effects::{bone_effects, state_bone};
use super::camera_effects::{camera_effects, camera_slot, mentions};
use super::paired_effects::{paired_effect, sided_effect};
use super::*;
use crate::gear_toggle::{FIELD_HASH, hash_list, hash_value};
use crate::vfx_markers::{FIELD_LINK, text};

#[test]
fn only_a_bone_the_default_model_lacks_can_name_a_spell() {
    let own = names(&["Root", "R_Flame", "L_Knee"]);
    assert_eq!(
        state_bone(&own, &names(&["Root"]), "AbcFlameThrower").as_deref(),
        Some("R_Flame")
    );
    assert_eq!(state_bone(&own, &own, "AbcFlameThrower"), None);
    assert_eq!(
        state_bone(&names(&["L_Flame", "R_Flame"]), &[], "AbcFlameThrower"),
        None
    );
}

fn effects_bin(prefix: &str) -> Vec<u8> {
    let systems = [
        ("cast", "Q_cas_01"),
        ("super", "Q_cas_02"),
        ("hit", "Q_hit"),
    ];
    let map = Value::Map {
        key: FIELD_HASH,
        value: FIELD_LINK,
        entries: systems
            .iter()
            .map(|(key, name)| {
                let system = h(&format!("{prefix}_{name}")).to_le_bytes().to_vec();
                (
                    hash_value(h(key)),
                    crate::vfx_markers::raw(FIELD_LINK, system),
                )
            })
            .collect(),
    };
    let mut entries = vec![
        entry("SkinCharacterDataProperties", 1, Vec::new()),
        entry("ResourceResolver", 2, vec![named("resourceMap", map)]),
    ];
    entries.extend(systems.iter().map(|(_, name)| {
        let name = format!("{prefix}_{name}");
        entry(
            "VfxSystemDefinitionData",
            h(&name),
            vec![named("particleName", text(&name))],
        )
    }));
    bin(entries)
}

fn generated(prefix: &str) -> Vec<u8> {
    let mut entries = parse_prop_file(&effects_bin(prefix)).expect("bin").entries;
    entries.retain(|e| e.class_hash != h("VfxSystemDefinitionData"));
    bin(entries)
}

#[test]
fn cast_effects_are_held_on_the_bone_by_the_spell_state() {
    let state = states(&["AbcFlameThrower"]).remove(0);
    let moved = bone_effects(
        &generated("Abc_Skin03"),
        &effects_bin("Abc_Skin03"),
        &effects_bin("Abc_Base"),
        "R_Flame",
        &state,
    )
    .expect("parses")
    .expect("moved");
    assert_eq!(
        moved.effects,
        names(&["Abc_Skin03_Q_cas_01", "Abc_Skin03_Q_cas_02"])
    );
    let file = parse_prop_file(&moved.skin).expect("bin");
    let skin = tree::parse_fields(&file.entries[0].body).expect("skin");
    let held = tree::field(&skin, h("PersistentEffectConditions"))
        .and_then(Value::items)
        .expect("conditions");
    assert_eq!(held.len(), 2);
    let table = tree::parse_fields(&file.entries[1].body).expect("table");
    let Some(Value::Map { entries, .. }) = tree::field(&table, h("resourceMap")) else {
        panic!("no table");
    };
    let keys: Vec<u32> = entries.iter().filter_map(|(k, _)| k.as_u32()).collect();
    assert_eq!(keys.len(), 3);
    assert!(keys.contains(&h("hit")));
    assert!(!keys.contains(&h("cast")) && !keys.contains(&h("super")));
}

#[test]
fn two_cast_effects_without_an_empowered_state_are_refused() {
    let mut state = states(&["AbcFlameThrower"]).remove(0);
    state.empowered.clear();
    let result = bone_effects(
        &generated("Abc_Skin03"),
        &effects_bin("Abc_Skin03"),
        &effects_bin("Abc_Base"),
        "R_Flame",
        &state,
    )
    .expect("parses");
    assert_eq!(result, Err("cast_effects_ambiguous"));
    assert_eq!(hash_list(&[1]).items().map(<[Value]>::len), Some(1));
}

fn conditions(skin_bin: &[u8]) -> Vec<Value> {
    let file = parse_prop_file(skin_bin).expect("bin");
    let skin = tree::parse_fields(&file.entries[0].body).expect("skin");
    tree::field(&skin, h("PersistentEffectConditions"))
        .and_then(Value::items)
        .map(<[Value]>::to_vec)
        .unwrap_or_default()
}

fn unused(names: &[&str]) -> BTreeMap<String, u32> {
    names.iter().map(|n| ((*n).to_owned(), h(n))).collect()
}

#[test]
fn a_camera_effect_names_its_spell_only_when_nothing_else_does() {
    for (name, slot) in [
        ("Abc_Skin03_R_CameraBoundVFX", Some(3)),
        ("Abc_Skin03_E_CameraOverlay", Some(2)),
        ("Abc_Skin03_R_CameraEffect", Some(3)),
        ("Abc_Skin03_R_CameraOverlay_KillMarker_1", None),
        ("Abc_Skin03_R_CameraOverlay_Dissipate", None),
        ("Abc_Skin03_R_Killed_CameraOverlay", None),
        ("Abc_Skin03_Z_Kill_CameraBoundVFX", None),
        ("Abc_Skin03_Z_CameraBoundVFX", Some(3)),
        ("Abc_Skin03_Recall_CameraFlash", None),
        ("Camera", None),
    ] {
        assert_eq!(camera_slot(name), slot, "{name}");
    }
}

#[test]
fn a_camera_effect_nobody_asks_for_plays_while_its_spell_lasts() {
    let found = unused(&["Abc_Skin03_R_CameraBoundVFX", "Abc_Skin03_Q_hit"]);
    let shown = camera_effects(&generated("Abc_Skin03"), &found, &states(&[]))
        .expect("parses")
        .expect("shown");
    assert_eq!(
        shown.effects,
        vec![(
            "Abc_Skin03_R_CameraBoundVFX".to_owned(),
            "AbcBomb".to_owned()
        )]
    );
    let held = conditions(&shown.skin);
    assert_eq!(held.len(), 1);
    let owner =
        tree::field(held[0].fields().expect("fields"), h("OwnerCondition")).expect("condition");
    assert_eq!(owner.class(), Some(h("OneTrueMaterialDriver")));
    let drivers = tree::field(owner.fields().expect("fields"), h("mDrivers"))
        .and_then(Value::items)
        .expect("drivers");
    assert_eq!(
        drivers.iter().map(Value::class).collect::<Vec<_>>(),
        vec![
            Some(h("HasBuffDynamicMaterialBoolDriver")),
            Some(h("IsAnimationPlayingDynamicMaterialBoolDriver")),
        ]
    );
}

#[test]
fn a_camera_effect_without_a_spell_letter_needs_the_buff_of_the_ultimate() {
    let found = unused(&["Abc_Skin03_Z_CameraBoundVFX"]);
    let shown = |states: &[SpellState]| {
        camera_effects(&generated("Abc_Skin03"), &found, states).expect("parses")
    };
    assert_eq!(shown(&states(&[])), Err("camera_effect_spell_unknown"));
    let effects = shown(&states(&["AbcBomb"])).expect("shown").effects;
    assert_eq!(effects[0].1, "AbcBomb");
}

#[test]
fn two_camera_effects_for_one_spell_are_refused() {
    let found = unused(&["Abc_Skin03_R_CameraBoundVFX", "Abc_Skin03_R_CameraOverlay"]);
    let result = camera_effects(&generated("Abc_Skin03"), &found, &states(&[])).expect("parses");
    assert_eq!(result, Err("camera_effects_ambiguous"));
}

#[test]
fn only_effects_the_default_skin_lacks_are_the_skins_own() {
    let own = own_effects(&effects_bin("Abc_Skin03"), &bin(Vec::new())).expect("keys");
    assert_eq!(own.len(), 3);
    let shared = own_effects(&effects_bin("Abc_Skin03"), &effects_bin("Abc_Base")).expect("keys");
    assert!(shared.is_empty());
    let file = parse_prop_file(&effects_bin("Abc_Skin03")).expect("bin");
    let wanted = own.values().copied().collect();
    let found = system_names(&file, &wanted).expect("names");
    assert_eq!(found.len(), 3);
    assert!(mentions(&effects_bin("Abc_Skin03"), h("hit")));
    assert!(!mentions(&effects_bin("Abc_Skin03"), h("absent")));
}

const JETS: [&str; 2] = ["L_Buffbone_Glb_Jetpack_Loc", "R_Buffbone_Glb_Jetpack_Roc"];

fn paired(
    effects: &[&str],
    own: &[&str],
    default: &[&str],
    states: &[SpellState],
) -> Result<super::paired_effects::PairedEffect, &'static str> {
    paired_effect(
        &generated("Abc_Skin03"),
        &unused(effects),
        &names(own),
        &names(default),
        states,
    )
    .expect("parses")
}

#[test]
fn an_effect_of_a_new_pair_of_bones_plays_on_both_while_the_buff_lasts() {
    let shown = paired(
        &["Abc_Skin03_R_LeftJet", "Abc_Skin03_Q_hit"],
        &JETS,
        &["Root"],
        &states(&["AbcBomb"]),
    )
    .expect("shown");
    assert_eq!(shown.effect, "Abc_Skin03_R_LeftJet");
    assert_eq!(shown.buff, "AbcBomb");
    assert_eq!(shown.bones, JETS.map(str::to_owned));
    let held = conditions(&shown.skin);
    assert_eq!(held.len(), 1);
    let fields = held[0].fields().expect("fields");
    let owner = tree::field(fields, h("OwnerCondition")).expect("condition");
    assert_eq!(owner.class(), Some(h("HasBuffDynamicMaterialBoolDriver")));
    let effects = tree::field(fields, h("PersistentVfxs"))
        .and_then(Value::items)
        .expect("effects");
    assert_eq!(effects.len(), 2);
}

#[test]
fn a_pair_that_is_not_certain_is_refused() {
    let jet = ["Abc_Skin03_R_LeftJet"];
    let all = states(&[]);
    assert_eq!(paired(&jet, &JETS, &JETS, &all), Err("no_paired_effect"));
    assert_eq!(paired(&jet, &JETS[..1], &[], &all), Err("no_paired_effect"));
    assert_eq!(
        paired(&jet, &["L_Jetpack", "R_Jetpack"], &[], &all),
        Err("no_paired_effect")
    );
    assert_eq!(
        paired(
            &["Abc_Skin03_R_LeftJet", "Abc_Skin03_R_RightJet"],
            &JETS,
            &[],
            &all
        ),
        Err("paired_effects_ambiguous")
    );
    assert_eq!(
        paired(&jet, &JETS, &[], &[]),
        Err("paired_effect_buff_unknown")
    );
    for name in ["Abc_Skin03_R_Jet", "Abc_Skin03_R_LeftJet_child", "Left"] {
        assert_eq!(sided_effect(name), None, "{name}");
    }
}

fn keys_bin(keys: &[u32]) -> Vec<u8> {
    let entries = keys
        .iter()
        .map(|key| {
            let system = crate::vfx_markers::raw(FIELD_LINK, 9u32.to_le_bytes().to_vec());
            (hash_value(*key), system)
        })
        .collect();
    let map = Value::Map {
        key: FIELD_HASH,
        value: FIELD_LINK,
        entries,
    };
    let fields = vec![named("resourceMap", map)];
    bin(vec![entry("ResourceResolver", 1, fields)])
}

#[test]
fn an_effect_played_by_either_graph_or_a_form_alias_is_not_unused() {
    let skin = keys_bin(&[
        h("Shared"),
        h("Own"),
        h(&format!("Bullet/FormKey1_{:08x}", h("Shared"))),
        h("Fired"),
    ]);
    let graphs = [Vec::new(), h("Fired").to_le_bytes().to_vec()];
    let own = unplayed_effects(&skin, &keys_bin(&[h("Shared")]), &graphs).expect("keys");
    assert_eq!(own.into_keys().collect::<Vec<_>>(), [h("Own")]);
}
