use super::*;
use crate::gear_toggle::named;
use bullet_wad::prop::{FIELD_STRING, PropEntry, PropFile};

mod sound;

const FIELD_LIST: u8 = 0x80;

fn make_skin_bin(skin_name: &str, skel: &str, mesh: &str, tags: &[&str]) -> Vec<u8> {
    let mesh_struct = Value::Struct {
        kind: crate::vfx_markers::FIELD_EMBED,
        class: h("SkinMeshDataProperties"),
        fields: vec![
            named("skeleton", text(skel)),
            named("simpleSkin", text(mesh)),
        ],
    };
    let audio_struct = Value::Struct {
        kind: crate::vfx_markers::FIELD_EMBED,
        class: h("SkinAudioProperties"),
        fields: vec![named(
            "tagEventList",
            Value::List {
                kind: FIELD_LIST,
                element: FIELD_STRING,
                items: tags.iter().map(|t| text(t)).collect(),
            },
        )],
    };
    let body = tree::write_fields(&[
        named("championSkinName", text(skin_name)),
        named("skinMeshProperties", mesh_struct),
        named("skinAudioProperties", audio_struct),
    ])
    .expect("write fields");
    serialize_prop_file(&PropFile {
        version: 2,
        links: Vec::new(),
        entries: vec![PropEntry {
            class_hash: SKIN_DATA_CLASS,
            key_hash: h("Characters/TestChamp/Skins/Skin0"),
            body,
        }],
    })
    .expect("serialize")
}

#[test]
fn fallback_rebuild_always_extends_unknown_asset() {
    let dir = std::env::temp_dir().join(format!("bullet_baseskin_pad_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir); // ignore-ok: fixture cleanup
    let mut source = b"abc".to_vec();
    source.extend_from_slice(&[0u8; 16]);
    write_rebuilt_asset(&dir, "assets/src.skl", "assets/test.skl", source.clone()).expect("write");
    let written = std::fs::read(dir.join("assets/test.skl")).expect("read");
    assert_eq!(written.len(), source.len() + 16);
    assert_ne!(written.last().copied(), Some(0));
    let _ = std::fs::remove_dir_all(&dir); // ignore-ok: fixture cleanup
}

#[test]
fn make_skin_bin_round_trips_mesh_and_name() {
    let bin = make_skin_bin("Yone", "base.skl", "base.skn", &["Yone", "YoneSkin10"]);
    let parsed = parse_prop_file(&bin).expect("parse");
    let fields = tree::parse_fields(&parsed.entries[0].body).expect("fields");
    assert_eq!(
        tree::field(&fields, h("championSkinName"))
            .and_then(raw_text)
            .as_deref(),
        Some("Yone")
    );
    let mesh = tree::field(&fields, h("skinMeshProperties"))
        .and_then(Value::fields)
        .expect("mesh");
    assert_eq!(
        tree::field(mesh, h("skeleton"))
            .and_then(raw_text)
            .as_deref(),
        Some("base.skl")
    );
}
