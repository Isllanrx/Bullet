use std::collections::BTreeSet;

use bullet_wad::prop::{PropEntry, PropFile, serialize_prop_file};

use super::clip_family::{clip_family, extend, shorten};
use super::part_family::{part_family, shown_parts};
use super::*;
use crate::gear_toggle::{FIELD_HASH, clip_at, hash_list, hash_value};

const SKIN_GRAPH: u32 = 0x44;
const BASE_GRAPH: u32 = 0x11;
const SPELLS: [&str; 4] = ["AbcFlameThrower", "AbcShield", "AbcGrenade", "AbcBomb"];

pub(super) fn entry(class: &str, key: u32, fields: Vec<tree::Field>) -> PropEntry {
    PropEntry {
        class_hash: h(class),
        key_hash: key,
        body: tree::write_fields(&fields).expect("fields"),
    }
}

pub(super) fn bin(entries: Vec<PropEntry>) -> Vec<u8> {
    serialize_prop_file(&PropFile {
        version: 3,
        links: Vec::new(),
        entries,
    })
    .expect("bin")
}

fn clip(tag: &str) -> Value {
    pointer(
        "AtomicClipData",
        vec![named("mTrackDataName", hash_value(h(tag)))],
    )
}

fn graph(key: u32, names: &[&str]) -> Vec<u8> {
    let map = Value::Map {
        key: FIELD_HASH,
        value: FIELD_POINTER,
        entries: names
            .iter()
            .map(|name| (hash_value(h(name)), clip(name)))
            .collect(),
    };
    bin(vec![entry(
        "AnimationGraphData",
        key,
        vec![named("mClipDataMap", map)],
    )])
}

fn script(name: &str, buff: bool) -> PropEntry {
    let mut fields = vec![named("mScriptName", text(name))];
    if buff {
        fields.push(named("mBuff", pointer("BuffData", Vec::new())));
    }
    entry("SpellObject", h(name), fields)
}

fn record(buffs: &[&str]) -> Vec<u8> {
    let names = Value::List {
        kind: FIELD_LIST,
        element: crate::vfx_markers::FIELD_STRING,
        items: SPELLS
            .iter()
            .map(|name| text(&format!("{name}Ability/{name}")))
            .collect(),
    };
    let mut entries = vec![entry(
        "CharacterRecord",
        1,
        vec![named("spellNames", names)],
    )];
    entries.extend(SPELLS.iter().map(|name| script(name, buffs.contains(name))));
    entries.push(script("AbcFlameThrowerVODangerZone", true));
    entries.push(script("AbcDangerZoneBuff", true));
    entries.push(script("AbcShieldBuff", true));
    entries.push(script("AbcOverheat", true));
    entries.push(script("AbcOverheatAttack", false));
    bin(entries)
}

pub(super) fn states(buffs: &[&str]) -> Vec<SpellState> {
    spell_states(&record(buffs), "Abc").expect("states")
}

const RESTING: [&str; 6] = ["Attack1", "Idle1", "Spell1", "Spell2", "Spell3", "Spell4"];

fn skin_graph(variants: &[&str]) -> Vec<u8> {
    graph(SKIN_GRAPH, &[&RESTING[..], variants].concat())
}

fn family(
    variants: &[&str],
    buffs: &[&str],
) -> Result<super::clip_family::ClipFamily, &'static str> {
    clip_family(
        &skin_graph(variants),
        SKIN_GRAPH,
        &graph(BASE_GRAPH, &RESTING),
        BASE_GRAPH,
        &states(buffs),
    )
    .expect("parses")
}

pub(super) fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|name| (*name).to_owned()).collect()
}

#[test]
fn a_hash_shortens_back_to_the_name_it_was_extended_from() {
    let full = extend(h("Spell2"), b"alt");
    assert_eq!(full, h("Spell2Alt"));
    assert_eq!(shorten(full, b"alt"), h("Spell2"));
}

#[test]
fn a_spell_state_carries_its_buff_and_its_empowered_form() {
    let states = states(&["AbcFlameThrower"]);
    assert!(states[0].has_buff && !states[1].has_buff);
    assert_eq!(states[0].empowered, ["AbcDangerZoneBuff", "AbcOverheat"]);
    assert!(states[1].empowered.is_empty());
}

#[test]
fn variants_of_every_spell_but_one_follow_that_spells_buff() {
    let family = family(
        &[
            "Attack1Alt",
            "IdleAlt",
            "Spell2Alt",
            "Spell3Alt",
            "Spell4Alt",
        ],
        &["AbcFlameThrower"],
    )
    .expect("family");
    assert_eq!(family.suffix, "alt");
    assert_eq!(family.state.script, "AbcFlameThrower");
    let expected: BTreeSet<(u32, u32)> = [
        ("Attack1", "Attack1Alt"),
        ("Idle1", "IdleAlt"),
        ("Spell2", "Spell2Alt"),
        ("Spell3", "Spell3Alt"),
        ("Spell4", "Spell4Alt"),
    ]
    .iter()
    .map(|(clip, variant)| (h(clip), h(variant)))
    .collect();
    assert_eq!(
        family.clips.iter().copied().collect::<BTreeSet<_>>(),
        expected
    );

    let file = parse_prop_file(&family.graph).expect("graph");
    let mut fields = tree::parse_fields(&file.entries[0].body).expect("fields");
    let clips = crate::clip_alias::clip_entries(&mut fields).expect("clips");
    let swapped = &clips[clip_at(clips, h("Spell2")).expect("spell")].1;
    assert_eq!(swapped.class(), Some(h("ConditionBoolClipData")));
    let part = |name: &str| {
        swapped
            .fields()
            .and_then(|f| tree::field(f, h(name)))
            .and_then(Value::as_u32)
            .expect("clip name")
    };
    assert_eq!(part("mTrueConditionClipName"), h("Spell2Alt"));
    let resting = clip_at(clips, part("mFalseConditionClipName")).expect("resting clip");
    assert_eq!(clips[resting].1, clip("Spell2"));
    let untouched = clip_at(clips, h("Spell1")).expect("spell");
    assert_eq!(clips[untouched].1, clip("Spell1"));
}

#[test]
fn variants_without_a_single_spell_state_are_refused() {
    assert_eq!(
        family(&["Spell2Alt", "Spell3Alt", "Spell4Alt"], &["AbcShield"]),
        Err("variant_state_unknown")
    );
    assert_eq!(
        family(&["Spell2Alt", "Spell3Alt"], &["AbcFlameThrower"]),
        Err("variant_state_unknown")
    );
}

#[test]
fn variants_of_spells_alone_are_ways_out_of_a_state_and_are_refused() {
    assert_eq!(
        family(&["Spell1_Out", "Spell2_Out", "Spell4_Out"], &["AbcGrenade"]),
        Err("variants_only_of_spells")
    );
}

#[test]
fn a_graph_without_variants_is_left_alone() {
    assert_eq!(family(&[], &["AbcFlameThrower"]), Err("no_unused_variants"));
    assert_eq!(
        family(&["Recall_Winddown", "Dance_Loop"], &["AbcFlameThrower"]),
        Err("no_spell_variants")
    );
}

fn skin() -> Vec<u8> {
    bin(vec![entry("SkinCharacterDataProperties", 1, Vec::new())])
}

fn second_look(
    parts: &[&str],
    hidden: &str,
    buffs: &[&str],
) -> Result<super::part_family::PartFamily, &'static str> {
    part_family(
        &skin(),
        &names(parts),
        hidden,
        &BTreeSet::new(),
        &states(buffs),
    )
    .expect("parses")
}

#[test]
fn a_separate_ultimate_model_replaces_every_visible_part() {
    let look = second_look(
        &[
            "Body",
            "Weapon",
            "Horn",
            "UltBody",
            "UltWeapon",
            "UltHair",
            "Stick",
        ],
        "UltBody,UltWeapon UltHair Stick",
        &["AbcBomb"],
    )
    .expect("look");
    assert_eq!(look.buff, "AbcBomb");
    assert_eq!(look.show, names(&["UltBody", "UltWeapon", "UltHair"]));
    assert_eq!(look.hide, names(&["Body", "Weapon", "Horn"]));
    assert_eq!(
        shown_parts(&look.skin).expect("shown"),
        [h("UltBody"), h("UltWeapon"), h("UltHair")].into()
    );
}

#[test]
fn part_by_part_alternatives_replace_only_their_own_part() {
    let look = second_look(
        &["Body", "Hair", "Gun", "BodyA", "HairA", "Prop"],
        "BodyA HairA Prop",
        &["AbcBomb"],
    )
    .expect("look");
    assert_eq!(look.show, names(&["BodyA", "HairA"]));
    assert_eq!(look.hide, names(&["Body", "Hair"]));
}

#[test]
fn a_second_look_needs_a_body_and_an_ultimate_buff() {
    let parts = ["Body", "Weapon", "UltBody", "UltWeapon"];
    assert_eq!(
        second_look(&parts, "UltBody UltWeapon", &[]),
        Err("second_look_state_unknown")
    );
    assert_eq!(
        second_look(
            &["Weapon", "Phone", "WeaponUlt", "PhoneUlt"],
            "WeaponUlt PhoneUlt",
            &["AbcBomb"]
        ),
        Err("no_second_look")
    );
}

#[test]
fn a_clip_the_blend_table_plays_as_a_transition_is_not_a_variant() {
    let variants = ["Spell1Out", "Spell2Out", "Spell4Out"];
    let mut file = bullet_wad::prop::parse_prop_file(&skin_graph(&variants)).expect("bin");
    let mut fields = tree::parse_fields(&file.entries[0].body).expect("fields");
    let transitions = variants
        .iter()
        .map(|name| {
            let played = vec![named("mClipName", hash_value(h(name)))];
            let blend = pointer("TransitionClipBlendData", played);
            (hash_value(h(name)), blend)
        })
        .collect();
    fields.push(named(
        "mBlendDataTable",
        Value::Map {
            key: FIELD_HASH,
            value: FIELD_POINTER,
            entries: transitions,
        },
    ));
    file.entries[0].body = tree::write_fields(&fields).expect("fields");
    let found = clip_family(
        &serialize_prop_file(&file).expect("bin"),
        SKIN_GRAPH,
        &graph(BASE_GRAPH, &RESTING),
        BASE_GRAPH,
        &states(&["AbcGrenade"]),
    )
    .expect("parses");
    assert_eq!(found, Err("no_unused_variants"));
}

fn chain(links: &[(&str, &str)]) -> Vec<u8> {
    let plain = RESTING
        .iter()
        .chain(&["Idle1Alt", "Spell2Alt", "Spell3Alt"])
        .map(|name| (hash_value(h(name)), clip(name)));
    let linked = links.iter().map(|(name, next)| {
        let order = named("mClipNameList", hash_list(&[h(next)]));
        (
            hash_value(h(name)),
            pointer("SequencerClipData", vec![order]),
        )
    });
    let map = Value::Map {
        key: FIELD_HASH,
        value: FIELD_POINTER,
        entries: plain.chain(linked).collect(),
    };
    let fields = vec![named("mClipDataMap", map)];
    bin(vec![entry("AnimationGraphData", SKIN_GRAPH, fields)])
}

fn loops(bytes: &[u8]) -> Vec<u32> {
    let mut file = bullet_wad::prop::parse_prop_file(bytes).expect("bin");
    let mut graph = tree::parse_fields(&file.entries.remove(0).body).expect("fields");
    let entries = crate::clip_alias::clip_entries(&mut graph).expect("clips");
    let reached = |start: u32| {
        let mut queue = vec![start];
        let mut seen = BTreeSet::new();
        while let Some(at) = queue.pop().and_then(|key| clip_at(entries, key)) {
            let mut refs = Vec::new();
            crate::gear_toggle::clip_refs(&entries[at].1, &mut refs);
            queue.extend(refs.into_iter().filter(|next| seen.insert(*next)));
        }
        seen
    };
    entries
        .iter()
        .filter_map(|(key, _)| key.as_u32())
        .filter(|key| reached(*key).contains(key))
        .collect()
}

#[test]
fn a_variant_that_plays_its_own_clip_again_never_loops() {
    for links in [
        &[("Spell1Alt", "Spell1")][..],
        &[
            ("Spell1Alt", "Bridge"),
            ("Bridge", "Step"),
            ("Step", "Spell1"),
        ][..],
    ] {
        let found = clip_family(
            &chain(links),
            SKIN_GRAPH,
            &graph(BASE_GRAPH, &RESTING),
            BASE_GRAPH,
            &states(&["AbcBomb", "AbcShield", "AbcGrenade", "AbcFlameThrower"]),
        )
        .expect("parses");
        let found = found.expect("a family");
        assert!(found.clips.contains(&(h("Spell1"), h("Spell1Alt"))));
        assert_eq!(loops(&found.graph), Vec::<u32>::new(), "{links:?}");
    }
}
