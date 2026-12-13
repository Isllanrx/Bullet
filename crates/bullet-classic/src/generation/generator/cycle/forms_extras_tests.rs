use super::forms_tests::{BANK, SKIN, elemental_build};
use super::tests::*;
use super::*;
use crate::form_state::{kick_key, state_key};
use crate::gear_toggle::h;
use bullet_wad::prop::tree::{self, Value};

fn sounds_of(clip: &Value) -> Vec<String> {
    let Some(Value::Map { entries, .. }) = clip
        .fields()
        .and_then(|f| tree::field(f, h("mEventDataMap")))
    else {
        return Vec::new();
    };
    entries
        .iter()
        .filter_map(|(_, event)| event.fields().and_then(|f| tree::field(f, h("mSoundName"))))
        .filter_map(|name| match name {
            Value::Raw { bytes, .. } => Some(String::from_utf8_lossy(&bytes[2..]).into_owned()),
            _ => None,
        })
        .collect()
}

#[test]
fn ctrl5_plays_the_forms_own_transformation_and_keeps_the_bank_the_game_ships() {
    let (mods_dir, folder) = elemental_build("transition_sound");
    let root = mods_dir.join(&folder).join("WAD").join("Zed.wad.client");

    let graph = std::fs::read(root.join(format!("data/characters/zed/animations/skin{SKIN}.bin")))
        .expect("form graph");
    let graph = parse_prop_file(&graph).expect("graph");
    let fields = tree::parse_fields(&graph.entries[0].body).expect("fields");
    let Some(Value::Map { entries: clips, .. }) = tree::field(&fields, h("mClipDataMap")) else {
        panic!("clips");
    };
    let clip = |key: u32| {
        &clips
            .iter()
            .find(|(k, _)| k.as_u32() == Some(key))
            .expect("clip")
            .1
    };
    let entering_storm = sounds_of(clip(kick_key(1)));
    assert!(
        entering_storm.contains(&"Play_sfx_Zed_Transform_Storm_buffactivate".to_owned()),
        "the storm form plays its own transformation: {entering_storm:?}"
    );
    // 合成 bank 没有任何余量：加 form 开关必然超过它自己的 usz，而 donor 池里没有 .bnk 槽，
    // 塞进贴图槽就成了「无事件」的静音 bank。装不回去时保留官方 bank，不额外挂事件，
    // 也不往动画图里塞对不上的开关 clip。
    assert!(!entering_storm.contains(&"Bullet_Form1_Sound".to_owned()));

    assert!(
        !root.join(BANK.to_ascii_lowercase()).exists(),
        "the bank is not copied when the form switches would not fit it"
    );

    let skin0 = generated_skin0(&mods_dir, &folder, "zed").expect("skin0");
    let skin = skin0
        .entries
        .iter()
        .find(|e| e.class_hash == SKIN_DATA_CLASS)
        .expect("skin");
    let skin = tree::parse_fields(&skin.body).expect("skin fields");
    let listed = tree::field(&skin, h("skinAudioProperties"))
        .and_then(Value::fields)
        .and_then(|a| tree::field(a, h("bankUnits")))
        .and_then(Value::items)
        .and_then(|units| units[0].fields())
        .and_then(|unit| tree::field(unit, h("events")))
        .and_then(Value::items)
        .map_or(0, <[Value]>::len);
    assert_eq!(
        listed, 1,
        "the bank keeps only the event the game ships; no form switch is added"
    );
}
