use super::super::*;
use crate::gear_toggle::named;
use crate::sound_bank::{Object, Section, SoundBank, wwise_id};
use banks::*;
use bullet_wad::prop::FIELD_STRING;

const FIELD_LIST: u8 = 0x80;

fn make_test_bank(version: u32, bank_id: u32, objects: Vec<Object>) -> Vec<u8> {
    let mut bkhd = Vec::new();
    bkhd.extend_from_slice(&version.to_le_bytes());
    bkhd.extend_from_slice(&bank_id.to_le_bytes());
    bkhd.extend_from_slice(&0u32.to_le_bytes());
    bkhd.extend_from_slice(&1u32.to_le_bytes());

    let mut hirc = (objects.len() as u32).to_le_bytes().to_vec();
    for obj in objects {
        let size = (obj.payload.len() + 4) as u32;
        hirc.push(obj.kind);
        hirc.extend_from_slice(&size.to_le_bytes());
        hirc.extend_from_slice(&obj.id.to_le_bytes());
        hirc.extend_from_slice(&obj.payload);
    }

    SoundBank {
        sections: vec![
            Section {
                tag: *b"BKHD",
                data: bkhd,
            },
            Section {
                tag: *b"HIRC",
                data: hirc,
            },
        ],
    }
    .write()
    .expect("write bank")
}

fn strings(items: &[&str]) -> Value {
    Value::List {
        kind: FIELD_LIST,
        element: FIELD_STRING,
        items: items.iter().map(|s| text(s)).collect(),
    }
}

fn bank_unit(name: &str, bank: &str, events: &[&str]) -> Value {
    Value::Struct {
        kind: crate::vfx_markers::FIELD_EMBED,
        class: h("BankUnit"),
        fields: vec![
            named("name", text(name)),
            named("bankPath", strings(&[bank])),
            named("events", strings(events)),
        ],
    }
}

#[test]
fn make_skin_bin_round_trips_mesh_and_audio_tags_and_sfx_bank() {
    let wad_dir = std::env::temp_dir().join(format!("bullet_audio_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&wad_dir); // ignore-ok: cleanup
    std::fs::create_dir_all(&wad_dir).expect("mkdir");

    let skin_sfx_rel = "ASSETS/Sounds/Neeko_Skin10_SFX_events.bnk";
    let base_sfx_rel = "ASSETS/Sounds/Neeko_Base_SFX_events.bnk";
    let skin_ev = wwise_id("Play_sfx_NeekoSkin10_Q");
    let alias_ev = wwise_id("Play_sfx_Neeko_Q");

    let skin_bank_bytes = make_test_bank(
        145,
        10,
        vec![
            Object {
                kind: HIRC_ACTION,
                id: 500,
                payload: vec![9, 8, 7],
            },
            Object {
                kind: HIRC_EVENT,
                id: skin_ev,
                payload: encode_actions(&[500], 145),
            },
        ],
    );
    let base_bank_bytes = make_test_bank(
        145,
        11,
        vec![Object {
            kind: HIRC_EVENT,
            id: alias_ev,
            payload: encode_actions(&[999], 145),
        }],
    );

    let write_local = |rel: &str, data: &[u8]| {
        let p = wad_dir.join(rel.to_ascii_lowercase());
        std::fs::create_dir_all(p.parent().expect("parent")).expect("mkdir p");
        std::fs::write(p, data).expect("write bnk");
    };
    write_local(skin_sfx_rel, &skin_bank_bytes);
    write_local(base_sfx_rel, &base_bank_bytes);

    let unit_base = bank_unit("Neeko_Base_SFX", base_sfx_rel, &["Play_sfx_Neeko_Q"]);
    let unit_skin = bank_unit(
        "Neeko_Skin10_SFX",
        skin_sfx_rel,
        &["Play_sfx_NeekoSkin10_Q"],
    );
    let audio_struct = Value::Struct {
        kind: crate::vfx_markers::FIELD_EMBED,
        class: h("SkinAudioProperties"),
        fields: vec![
            named(
                "tagEventList",
                Value::List {
                    kind: FIELD_LIST,
                    element: FIELD_STRING,
                    items: vec![text("Neeko"), text("NeekoSkin10")],
                },
            ),
            named(
                "bankUnits",
                Value::List {
                    kind: FIELD_LIST,
                    element: crate::vfx_markers::FIELD_EMBED,
                    items: vec![unit_base, unit_skin],
                },
            ),
        ],
    };
    let mut fields = vec![named("skinAudioProperties", audio_struct)];

    let mut dummy_header = vec![0u8; 272];
    dummy_header[0] = b'R';
    dummy_header[1] = b'W';
    dummy_header[2] = 3;
    let dummy_wad_path = wad_dir.join("Neeko.wad.client");
    std::fs::write(&dummy_wad_path, &dummy_header).expect("stub wad");
    let wad = WadFile::open_toc_only(&dummy_wad_path).expect("open stub wad");

    let mut shipped = BTreeMap::new();
    let changed = audio::rebase_skin_audio(
        &wad,
        "neeko",
        &mut fields,
        Some(&DefaultAudio {
            tags: vec!["Neeko".to_owned()],
            events: vec!["Play_sfx_Neeko_Q".to_owned()],
        }),
        &wad_dir,
        &mut shipped,
    )
    .expect("rebase audio");
    assert!(changed);

    let tags = units::string_items(
        tree::field(&fields, h("skinAudioProperties"))
            .and_then(Value::fields)
            .expect("audio"),
        "tagEventList",
    );
    assert_eq!(tags, vec!["Neeko".to_string()]);

    let patched_skin_bank = ParsedEventBank::parse_bytes(
        &std::fs::read(wad_dir.join(skin_sfx_rel.to_ascii_lowercase())).expect("read"),
    )
    .expect("parse skin bank");
    assert_eq!(patched_skin_bank.event_actions(alias_ev), Some(vec![500]));

    let patched_base_bank = ParsedEventBank::parse_bytes(
        &std::fs::read(wad_dir.join(base_sfx_rel.to_ascii_lowercase())).expect("read"),
    )
    .expect("parse base bank");
    assert!(!patched_base_bank.has_event(alias_ev));
    let audio_fields = tree::field(&fields, h("skinAudioProperties"))
        .and_then(Value::fields)
        .expect("audio");
    let evs: Vec<String> = units::snapshot_units(audio_fields)
        .into_iter()
        .flat_map(|u| u.events)
        .collect();
    assert!(
        evs.iter().any(|e| e == "Play_sfx_Neeko_Q")
            && !evs.iter().any(|e| e == "Play_sfx_NeekoSkin10_Q")
    );

    let _ = std::fs::remove_dir_all(&wad_dir); // ignore-ok: cleanup
}

#[test]
fn every_tag_the_default_skin_posts_under_gets_the_skin_sound() {
    let wad_dir = std::env::temp_dir().join(format!("bullet_tag_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&wad_dir); // ignore-ok: probe output may not exist yet
    std::fs::create_dir_all(wad_dir.join("assets")).expect("mkdir");
    let skin_rel = "assets/azir_skin01_sfx_events.bnk";
    let base_rel = "assets/azir_base_sfx_events.bnk";
    let event = |name: &str, action: u32| Object {
        kind: HIRC_EVENT,
        id: wwise_id(name),
        payload: encode_actions(&[action], 145),
    };
    let skin_events = [
        event("Play_sfx_AzirSkin01_Q", 500),
        event("Play_sfx_AzirSkin01_E", 501),
    ];
    let base_events = vec![event("Play_sfx_Azir_Q", 999)];
    let skin_bank = make_test_bank(145, 10, skin_events.to_vec());
    std::fs::write(wad_dir.join(skin_rel), skin_bank).expect("write");
    std::fs::write(wad_dir.join(base_rel), make_test_bank(145, 11, base_events)).expect("write");

    let mut fields = vec![named(
        "skinAudioProperties",
        Value::Struct {
            kind: crate::vfx_markers::FIELD_EMBED,
            class: h("SkinAudioProperties"),
            fields: vec![
                named(
                    "tagEventList",
                    strings(&["Azir", "Azir_Base", "AzirSkin01"]),
                ),
                named(
                    "bankUnits",
                    Value::List {
                        kind: FIELD_LIST,
                        element: crate::vfx_markers::FIELD_EMBED,
                        items: vec![
                            bank_unit(
                                "Azir_Skin01_SFX",
                                skin_rel,
                                &["Play_sfx_AzirSkin01_Q", "Play_sfx_AzirSkin01_E"],
                            ),
                            bank_unit("Azir_Base_SFX", base_rel, &[]),
                        ],
                    },
                ),
            ],
        },
    )];
    let mut header = vec![0u8; 272];
    header[..3].copy_from_slice(b"RW\x03");
    let wad_path = wad_dir.join("Azir.wad.client");
    std::fs::write(&wad_path, &header).expect("stub wad");
    let wad = WadFile::open_toc_only(&wad_path).expect("open stub wad");

    audio::rebase_skin_audio(
        &wad,
        "azir",
        &mut fields,
        Some(&DefaultAudio {
            tags: vec!["Azir".to_owned(), "Azir_Base".to_owned()],
            events: vec!["Play_sfx_Azir_Q".to_owned()],
        }),
        &wad_dir,
        &mut BTreeMap::new(),
    )
    .expect("rebase audio");

    let bank = |rel: &str| {
        ParsedEventBank::parse_bytes(&std::fs::read(wad_dir.join(rel)).expect("read"))
            .expect("parse")
    };
    let skin = bank(skin_rel);
    assert_eq!(
        skin.event_actions(wwise_id("Play_sfx_Azir_Q")),
        Some(vec![500])
    );
    assert_eq!(
        skin.event_actions(wwise_id("Play_sfx_Azir_Base_Q")),
        Some(vec![500])
    );
    assert!(!skin.has_event(wwise_id("Play_sfx_Azir_E")));
    assert!(!bank(base_rel).has_event(wwise_id("Play_sfx_Azir_Q")));

    let _ = std::fs::remove_dir_all(&wad_dir); // ignore-ok: probe output cleanup
}

#[test]
fn event_actions_codec_handles_legacy_and_var_uint_versions() {
    let actions = vec![0x1122_3344u32, 0xAABB_CCDDu32];
    let enc_legacy = encode_actions(&actions, 110);
    assert_eq!(decode_actions(&enc_legacy, 110), Some(actions.clone()));

    let enc_modern = encode_actions(&actions, 145);
    assert_eq!(decode_actions(&enc_modern, 145), Some(actions));

    let big: Vec<u32> = (0..130).collect();
    let enc_big = encode_actions(&big, 145);
    assert_eq!(enc_big[0..2], [0x81, 0x02]);
    assert_eq!(decode_actions(&enc_big, 145), Some(big));
}

#[test]
fn sidecar_extracts_matching_actions_and_aliases() {
    let src_id = wwise_id("Play_vo_NeekoSkin10_Attack");
    let alias_id = wwise_id("Play_vo_Neeko_Attack");
    let raw = make_test_bank(
        145,
        99,
        vec![
            Object {
                kind: HIRC_ACTION,
                id: 777,
                payload: vec![1, 2, 3, 4],
            },
            Object {
                kind: HIRC_EVENT,
                id: src_id,
                payload: encode_actions(&[777], 145),
            },
        ],
    );
    let parsed = ParsedEventBank::parse_bytes(&raw).expect("parse");
    let bank_id = wwise_id("Neeko_Skin10_VO_basetag_events");
    let first = parsed
        .extract_sidecar(bank_id, &[(alias_id, src_id)], None)
        .expect("extract first");
    let second_alias = wwise_id("Play_vo_NeekoClone_Move");
    let sidecar_bytes = parsed
        .extract_sidecar(bank_id, &[(second_alias, src_id)], Some(&first))
        .expect("merge second");
    let sidecar = ParsedEventBank::parse_bytes(&sidecar_bytes).expect("parse sidecar");
    assert!(sidecar.has_event(alias_id) && sidecar.has_event(second_alias));
    assert_eq!(sidecar.event_actions(alias_id), Some(vec![777]));
    assert_eq!(sidecar.event_actions(second_alias), Some(vec![777]));
    assert_eq!(
        sidecar_path(
            "ASSETS/Sounds/Wwise2016/VO/pt_BR/Characters/Neeko/Skins/Skin10/Neeko_Skin10_VO_events.bnk"
        ),
        "ASSETS/Sounds/Wwise2016/VO/Characters/Neeko/Skins/Skin10/Neeko_Skin10_VO_basetag_events.bnk"
    );
    let viego =
        "assets/sounds/wwise2016/vo/en_us/characters/viego/skins/skin43/viego_skin43_vo_events.bnk";
    for (loc, want) in [
        (
            "pt_BR",
            "assets/sounds/wwise2016/vo/pt_br/characters/viego/skins/skin43/viego_skin43_vo_events.bnk",
        ),
        (
            "zh_CN",
            "assets/sounds/wwise2016/vo/zh_cn/characters/viego/skins/skin43/viego_skin43_vo_events.bnk",
        ),
    ] {
        assert_eq!(
            banks::localized_bank_path(viego, loc).as_deref(),
            Some(want)
        );
    }
}

#[test]
fn live_neeko_skin10_rebases_tags_and_sound_banks_if_installed() {
    let game = Path::new(r"D:\Riot Games\League of Legends\Game");
    if !game.join("DATA/FINAL/Champions/Neeko.wad.client").is_file() {
        return;
    }
    let mods_dir = std::env::temp_dir().join(format!("bullet_live_rebase_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&mods_dir); // ignore-ok: cleanup before live test
    let neeko = crate::generator::StandardChampion::open(game, "Neeko").expect("open neeko");
    let folder = neeko
        .build_mod(10, None, &mods_dir)
        .expect("build neeko 10");
    let skin0 = std::fs::read(
        mods_dir
            .join(&folder)
            .join("WAD/Neeko.wad.client/data/characters/neeko/skins/skin0.bin"),
    )
    .expect("read");
    let prop = parse_prop_file(&skin0).expect("parse");
    let entry = prop
        .entries
        .iter()
        .find(|e| e.class_hash == SKIN_DATA_CLASS)
        .expect("skin");
    let fields = tree::parse_fields(&entry.body).expect("fields");
    let audio = tree::field(&fields, h("skinAudioProperties"))
        .and_then(Value::fields)
        .expect("audio");
    let tags = units::string_items(audio, "tagEventList");
    assert!(
        !tags
            .iter()
            .any(|t| t.to_ascii_lowercase().contains("skin10")),
        "leak: {tags:?}"
    );
    assert_eq!(
        tree::field(&fields, h("championSkinName"))
            .and_then(raw_text)
            .as_deref(),
        Some("Neeko")
    );
    let _ = std::fs::remove_dir_all(&mods_dir); // ignore-ok: cleanup after live test
}
