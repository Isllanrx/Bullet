use super::forms_tests::{BANK, SKIN, elemental_build, elementalist_skin, maskless_graph, models};
use super::tests::*;
use super::*;
use crate::form_state::{kick_key, state_key};
use crate::gear_toggle::{h, hash_value, named};
use crate::vfx_markers::embed;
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
fn ctrl5_plays_the_forms_own_transformation_and_switches_the_skins_sounds_to_that_form() {
    let (mods_dir, folder) = elemental_build("transition_sound");
    let root = mods_dir.join(&folder).join("WAD").join("Zed.wad.client");

    let graph = std::fs::read(root.join(format!(
        "data/characters/zed/animations/skin{SKIN}_bulletforms.bin"
    )))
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
    assert!(entering_storm.contains(&"Bullet_Form1_Sound".to_owned()));
    assert!(sounds_of(clip(state_key(0))).contains(&"Bullet_Form0_Sound".to_owned()));

    let bank = std::fs::read(root.join(BANK.to_ascii_lowercase())).expect("bank");
    let objects = crate::sound_bank::parse(&bank)
        .expect("bank")
        .objects()
        .expect("objects");
    for form in 0..2 {
        let id = crate::sound_bank::wwise_id(&format!("Bullet_Form{form}_Sound"));
        assert!(
            objects.iter().any(|o| o.kind == 4 && o.id == id),
            "form {form} event"
        );
    }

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
    assert_eq!(listed, 3, "the bank's own event plus one per form");
}

#[test]
fn form_audio_counts_one_sound_event_per_form() {
    let mut entries = vec![(wad_path_hash(&skin_bin("zed", SKIN)), elementalist_skin())];
    entries.extend(models());
    let game = standard_game("form_audio_events", &entries);
    let champion = StandardChampion::open(&game, "Zed").expect("open");
    let skin = elementalist_skin();
    let graph_key = h(&format!("Characters/Zed/Animations/Skin{SKIN}"));
    let audio = champion
        .form_audio(&skin, &maskless_graph(), graph_key, 2, &skin)
        .expect("form audio");
    assert_eq!(audio.events, 2);
    assert_eq!(audio.bank_path, BANK);
    let _ = std::fs::remove_dir_all(&game); // ignore-ok: fixture cleanup
}

#[test]
fn the_form_cycle_reads_the_graph_the_earlier_repairs_wrote() {
    let path = "data/characters/zed/animations/skin1.bin";
    let dir = standard_game(
        "repaired_graph",
        &[(wad_path_hash(path), b"original".to_vec())],
    );
    let champion = StandardChampion::open(&dir, "Zed").expect("open");
    let wad_root = dir.join("repaired");
    let links = [path.to_owned()];
    let read = || champion.animations(&links, &wad_root).expect("graphs").0;
    assert_eq!(read(), [(path.to_owned(), b"original".to_vec())]);
    std::fs::create_dir_all(wad_root.join("data/characters/zed/animations")).expect("dir");
    std::fs::write(wad_root.join(path), b"repaired").expect("write");
    assert_eq!(read(), [(path.to_owned(), b"repaired".to_vec())]);
    let _ = std::fs::remove_dir_all(&dir); // ignore-ok: fixture cleanup
}

#[test]
fn an_unreadable_skeleton_leaves_the_cycle_to_a_graph_with_its_own_masks() {
    let game = standard_game("unreadable_bones", &[]);
    let champion = StandardChampion::open(&game, "Zed").expect("open");
    let key = prop_key_hash(&format!("Characters/Zed/Animations/Skin{SKIN}"));
    let mut masked = parse_prop_file(&maskless_graph()).expect("graph");
    let mut fields = tree::parse_fields(&masked.entries[0].body).expect("fields");
    let weight = Value::Raw {
        kind: 10,
        bytes: 1f32.to_le_bytes().to_vec(),
    };
    let weights = Value::List {
        kind: 0x80,
        element: 10,
        items: vec![weight; 2],
    };
    fields.push(named(
        "mMaskDataMap",
        Value::Map {
            key: crate::gear_toggle::FIELD_HASH,
            value: 0x83,
            entries: vec![(
                hash_value(h("All")),
                embed("MaskData", vec![named("mWeightList", weights)]),
            )],
        },
    ));
    masked.entries[0].body = tree::write_fields(&fields).expect("body");
    let animations = super::form_steps::Animations(vec![
        ("data/maskless.bin".into(), maskless_graph()),
        (
            "data/masked.bin".into(),
            serialize_prop_file(&masked).expect("graph"),
        ),
    ]);
    let swaps = ["Sword", "Lance"].map(|part| crate::gear_toggle::GearSwap {
        show: vec![h(part)],
        hide: Vec::new(),
        equip: None,
        transition: None,
    });

    let built = champion
        .cycle_graph(
            &skin_with_graph("Zed", SKIN, 1),
            key,
            None,
            &swaps,
            &[h("BulletForm1")],
            &animations,
        )
        .expect("an unreadable skeleton is not a failure");

    assert_eq!(built.map(|(path, _)| path), Some("data/masked.bin".into()));
    let _ = std::fs::remove_dir_all(&game); // ignore-ok: fixture cleanup
}
