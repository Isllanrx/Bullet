use bullet_wad::prop::tree::Value;

use super::super::tests::{bin, entry};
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
