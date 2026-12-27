use bullet_wad::prop::tree::Value;

use super::super::tests::{bin, entry};
use super::table::{RUN_HASTE, RUN_HOMEGUARD, RUN_PASSIVE, RUN_ULT};
use super::*;
use crate::gear_toggle::FIELD_HASH;
use crate::vfx_markers::{FIELD_POINTER, text};

const GRAPH: u32 = 7;

fn graph(clips: &[u32]) -> Vec<u8> {
    let entries = clips
        .iter()
        .map(|clip| {
            let track = vec![named("mTrackDataName", hash_value(*clip))];
            (hash_value(*clip), pointer("AtomicClipData", track))
        })
        .collect();
    let map = Value::Map {
        key: FIELD_HASH,
        value: FIELD_POINTER,
        entries,
    };
    bin(vec![entry(
        "AnimationGraphData",
        GRAPH,
        vec![named("mClipDataMap", map)],
    )])
}

fn record(buffs: &[&str]) -> Vec<u8> {
    let spells = buffs.iter().map(|buff| {
        let fields = vec![
            named("mScriptName", text(buff)),
            named("mBuff", pointer("BuffData", Vec::new())),
        ];
        entry("SpellObject", h(buff), fields)
    });
    bin(spells.collect())
}

fn clip_of(graph: &[u8], clip: u32) -> Value {
    let file = parse_prop_file(graph).expect("bin");
    let mut fields = tree::parse_fields(&file.entries[0].body).expect("graph");
    let entries = clip_entries(&mut fields).expect("clips");
    let at = clip_at(entries, clip).expect("clip");
    entries[at].1.clone()
}

fn target(clip: &Value, name: &str) -> u32 {
    tree::field(clip.fields().expect("fields"), h(name))
        .and_then(Value::as_u32)
        .expect("clip name")
}

#[test]
fn a_run_follows_the_ultimate_then_the_homeguard_then_its_usual_clip() {
    let looks = clip_looks_of("masteryi", &[12, 11]);
    let bytes = clip_looks(
        &graph(&[RUN_HASTE, RUN_HOMEGUARD, RUN_ULT]),
        GRAPH,
        &record(&["Highlander"]),
        &looks,
    )
    .expect("parses")
    .expect("changed");
    let run = clip_of(&bytes, RUN_HASTE);
    assert_eq!(target(&run, "mTrueConditionClipName"), RUN_ULT);
    let resting = clip_of(&bytes, target(&run, "mFalseConditionClipName"));
    assert_eq!(target(&resting, "mTrueConditionClipName"), RUN_HOMEGUARD);
    let usual = clip_of(&bytes, target(&resting, "mFalseConditionClipName"));
    assert_eq!(target(&usual, "mTrackDataName"), RUN_HASTE);
}

#[test]
fn a_missing_clip_or_buff_leaves_the_graph_alone() {
    let looks = clip_looks_of("Darius", &[15]);
    let clips = [0xd991_9b4c, 0x160b_54db, 0x8f45_a031, 0x2b4d_079c];
    let changed = |clips: &[u32], buffs: &[&str]| {
        clip_looks(&graph(clips), GRAPH, &record(buffs), &looks).expect("parses")
    };
    assert!(changed(&clips, &["DariusNoxianTacticsONH"]).is_ok());
    assert_eq!(
        changed(&clips[..3], &["DariusNoxianTacticsONH"]),
        Err("clip_look_clip_missing")
    );
    assert_eq!(changed(&clips, &[]), Err("clip_look_state_missing"));
    assert!(clip_looks_of("Darius", &[1]).is_empty());
}

#[test]
fn a_clip_that_leads_back_to_the_changed_one_never_loops() {
    let mut bytes = parse_prop_file(&graph(&[RUN_HASTE, RUN_PASSIVE, 0xbc1e_f3fb])).expect("bin");
    let mut fields = tree::parse_fields(&bytes.entries[0].body).expect("graph");
    let entries = clip_entries(&mut fields).expect("clips");
    let at = clip_at(entries, RUN_PASSIVE).expect("clip");
    entries[at].1 = conditional(while_buff("Other"), RUN_PASSIVE, RUN_HASTE);
    bytes.entries[0].body = tree::write_fields(&fields).expect("graph");
    let bytes = serialize_prop_file(&bytes).expect("bin");
    let looks = clip_looks_of("Ekko", &[19]);
    let bytes = clip_looks(&bytes, GRAPH, &record(&["EkkoPassiveSpeed"]), &looks)
        .expect("parses")
        .expect("changed");
    let run = clip_of(&bytes, RUN_HASTE);
    assert_eq!(target(&run, "mTrueConditionClipName"), RUN_PASSIVE);
    let kept = target(&run, "mFalseConditionClipName");
    let passive = clip_of(&bytes, RUN_PASSIVE);
    assert_eq!(target(&passive, "mFalseConditionClipName"), kept);
}

#[test]
fn a_form_has_its_own_clips() {
    let looks = clip_looks_of("Kayn", &[20]);
    let mut clips: Vec<u32> = Vec::new();
    for look in &looks {
        for change in look.changes {
            clips.push(change.clip);
            if let Plays::Clip(clip) = change.during {
                clips.push(clip);
            }
        }
    }
    clips.sort_unstable();
    clips.dedup();
    let bytes = clip_looks(&graph(&clips), GRAPH, &record(&[]), &looks)
        .expect("parses")
        .expect("changed");
    let attack = clip_of(&bytes, 0x56b1_e924);
    assert_eq!(target(&attack, "mTrueConditionClipName"), 0x5c92_74a8);
    let others = clip_of(&bytes, target(&attack, "mFalseConditionClipName"));
    assert_eq!(target(&others, "mTrueConditionClipName"), 0x2df4_c6bb);
}

#[test]
fn a_clip_without_the_named_event_is_refused() {
    let looks = clip_looks_of("Yasuo", &[9]);
    let When::BuffUnlessPlaying { clips, unless, .. } = looks[0].when else {
        panic!("Yasuo 9 watches its moves");
    };
    let changed: Vec<u32> = looks[0].changes.iter().map(|change| change.clip).collect();
    let present = [&changed[..], clips, &[unless]].concat();
    let result =
        clip_looks(&graph(&present), GRAPH, &record(&["YasuoQ1"]), &looks).expect("parses");
    assert_eq!(result, Err("clip_look_event_missing"));
}

#[test]
fn a_look_watching_a_clip_the_graph_dropped_is_refused() {
    let looks = clip_looks_of("Lucian", &[72]);
    let clips: Vec<u32> = looks
        .iter()
        .flat_map(|look| look.changes)
        .map(|change| change.clip)
        .collect();
    let result = clip_looks(&graph(&clips), GRAPH, &record(&[]), &looks).expect("parses");
    assert_eq!(result, Err("clip_look_clip_missing"));
}
