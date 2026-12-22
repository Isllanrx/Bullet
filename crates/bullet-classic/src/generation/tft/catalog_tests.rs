use bullet_wad::hash::{prop_key_hash, relative_path_hash};
use bullet_wad::prop::tree::{Field, Value, field, parse_fields, write_fields};
use bullet_wad::prop::{PropEntry, PropFile, parse_prop_file, serialize_prop_file};

use super::catalog::{catalog_bin, swap_catalog_entries};
use super::tests::{TempDir, write_hashed_wad};
use super::*;

const FIELD_U32: u8 = 7;
const FIELD_STRING: u8 = 16;
const FIELD_EMBED: u8 = 0x83;

fn string_value(text: &str) -> Value {
    let len = u16::try_from(text.len()).expect("short string");
    let mut bytes = len.to_le_bytes().to_vec();
    bytes.extend_from_slice(text.as_bytes());
    Value::Raw {
        kind: FIELD_STRING,
        bytes,
    }
}

fn u32_value(value: u32) -> Value {
    Value::Raw {
        kind: FIELD_U32,
        bytes: value.to_le_bytes().to_vec(),
    }
}

fn catalog_object(item_id: u32, content: &str, extra: u32) -> Vec<u8> {
    let catalog = Value::Struct {
        kind: FIELD_EMBED,
        class: prop_key_hash("CatalogEntry"),
        fields: vec![
            Field {
                name: prop_key_hash("contentId"),
                value: string_value(content),
            },
            Field {
                name: prop_key_hash("itemID"),
                value: u32_value(item_id),
            },
        ],
    };
    write_fields(&[
        Field {
            name: prop_key_hash("mDisplayName"),
            value: string_value(&format!("display_{extra}")),
        },
        Field {
            name: prop_key_hash("catalogEntry"),
            value: catalog,
        },
        Field {
            name: prop_key_hash("mExtra"),
            value: u32_value(extra),
        },
    ])
    .expect("object body")
}

fn catalog_prop(class: &str) -> PropFile {
    let class_hash = prop_key_hash(class);
    let object = |key: u32, id: u32, content: &str| PropEntry {
        class_hash,
        key_hash: key,
        body: catalog_object(id, content, key),
    };
    PropFile {
        version: 3,
        links: vec!["data/shared.bin".into()],
        entries: vec![
            object(10, 1, "base-boom-content"),
            object(11, 77, "star-guardian-boom"),
            object(12, 3, "other"),
            PropEntry {
                class_hash: prop_key_hash("SomethingElse"),
                key_hash: 13,
                body: catalog_object(1, "unrelated", 13),
            },
        ],
    }
}

fn catalog_of(body: &[u8]) -> Value {
    let fields = parse_fields(body).expect("fields");
    field(&fields, prop_key_hash("catalogEntry"))
        .cloned()
        .expect("catalogEntry")
}

fn without_catalog(body: &[u8]) -> Vec<Field> {
    let catalog = prop_key_hash("catalogEntry");
    parse_fields(body)
        .expect("fields")
        .into_iter()
        .filter(|f| f.name != catalog)
        .collect()
}

#[test]
fn literal_hashes_match_the_game_names() {
    assert_eq!(prop_key_hash("TFTDamageSkin"), 0x8701_b32d);
    assert_eq!(prop_key_hash("TftMapSkin"), 0xa2d0_42b0);
    assert_eq!(prop_key_hash("TftZoomSkin"), 0x2753_42a3);
    assert_eq!(prop_key_hash("catalogEntry"), 0x242e_d7dc);
    assert_eq!(prop_key_hash("itemID"), 0x13bd_dc7b);
    for category in [TftCategory::Boom, TftCategory::Portal, TftCategory::Arena] {
        let bin = catalog_bin(category).expect("catalog category");
        let relative = format!("{:016x}.bin", bin.wad_hash);
        assert_eq!(relative_path_hash(&relative), bin.wad_hash);
    }
    assert_eq!(catalog_bin(TftCategory::Tactician), None);
}

#[test]
fn swap_exchanges_only_the_catalog_entries() {
    let original = catalog_prop("TFTDamageSkin");
    let mut prop = original.clone();
    let class = prop_key_hash("TFTDamageSkin");
    let outcome = swap_catalog_entries(&mut prop, class, 1, 77).expect("swap");
    assert_eq!(outcome, Ok(()));

    let parsed = parse_prop_file(&serialize_prop_file(&prop).expect("serialize")).expect("parse");
    assert_eq!(parsed.links, original.links);
    let keys = |p: &PropFile| {
        p.entries
            .iter()
            .map(|e| (e.class_hash, e.key_hash))
            .collect::<Vec<_>>()
    };
    assert_eq!(keys(&parsed), keys(&original));

    let (donor, target) = (&parsed.entries[0].body, &parsed.entries[1].body);
    assert_eq!(catalog_of(donor), catalog_of(&original.entries[1].body));
    assert_eq!(catalog_of(target), catalog_of(&original.entries[0].body));
    assert_eq!(
        without_catalog(donor),
        without_catalog(&original.entries[0].body)
    );
    assert_eq!(
        without_catalog(target),
        without_catalog(&original.entries[1].body)
    );
    assert_eq!(parsed.entries[2], original.entries[2]);
    assert_eq!(parsed.entries[3], original.entries[3]);
    assert_eq!(
        serialize_prop_file(&prop).expect("serialize").len(),
        serialize_prop_file(&original).expect("serialize").len()
    );
}

#[test]
fn swap_skips_missing_items_and_other_classes() {
    let original = catalog_prop("TFTDamageSkin");
    let class = prop_key_hash("TFTDamageSkin");
    let mut prop = original.clone();
    assert_eq!(
        swap_catalog_entries(&mut prop, class, 999, 77).expect("swap"),
        Err(TftSkip::DonorItemMissing)
    );
    assert_eq!(
        swap_catalog_entries(&mut prop, class, 1, 999).expect("swap"),
        Err(TftSkip::TargetItemMissing)
    );
    assert_eq!(
        swap_catalog_entries(&mut prop, class, 1, 1).expect("swap"),
        Err(TftSkip::SameEntry)
    );
    assert_eq!(
        swap_catalog_entries(&mut prop, prop_key_hash("TftMapSkin"), 1, 77).expect("swap"),
        Err(TftSkip::DonorItemMissing)
    );
    assert_eq!(prop, original);
}

fn boom_swap(donor_id: u32, target_id: u32) -> TftLoadout {
    TftLoadout {
        boom: Some(TftSwap {
            donor_id,
            donor_path: format!("data/tft/catalog/boom/{donor_id}"),
            target_id,
            target_path: format!("data/tft/catalog/boom/{target_id}"),
            name: "Star Boom".into(),
        }),
        ..TftLoadout::default()
    }
}

fn global_with(dir: &TempDir, hash: u64, prop: &PropFile) -> PathBuf {
    let game_dir = dir.path().join("Game");
    write_hashed_wad(
        &game_dir.join("DATA/FINAL/Global.wad.client"),
        vec![
            (0x1111, b"not a prop".to_vec()),
            (hash, serialize_prop_file(prop).expect("serialize")),
        ],
    );
    game_dir
}

fn built_boom(mods_dir: &Path, hash: u64) -> PropFile {
    let path = mods_dir
        .join(TFT_MOD_FOLDER)
        .join("WAD/Global.wad.client")
        .join(format!("{hash:016x}.bin"));
    parse_prop_file(&std::fs::read(path).expect("catalog bin written")).expect("valid prop")
}

#[test]
fn builds_boom_at_the_literal_global_hash() {
    let dir = TempDir::new("boom");
    let hash = catalog_bin(TftCategory::Boom).expect("boom").wad_hash;
    let original = catalog_prop("TFTDamageSkin");
    let game_dir = global_with(&dir, hash, &original);
    let mods_dir = dir.path().join("mods");

    let built = build_tft_mod(&game_dir, &mods_dir, &boom_swap(1, 77)).expect("build");
    assert_eq!(built.as_deref(), Some(TFT_MOD_FOLDER));
    let parsed = built_boom(&mods_dir, hash);
    assert_eq!(
        catalog_of(&parsed.entries[0].body),
        catalog_of(&original.entries[1].body)
    );
}

#[test]
fn finds_a_moved_catalog_bin_by_class() {
    let dir = TempDir::new("moved");
    let moved = 0x0123_4567_89ab_cdef;
    let original = catalog_prop("TFTDamageSkin");
    let game_dir = global_with(&dir, moved, &original);
    let mods_dir = dir.path().join("mods");

    let built = build_tft_mod(&game_dir, &mods_dir, &boom_swap(1, 77)).expect("build");
    assert_eq!(built.as_deref(), Some(TFT_MOD_FOLDER));
    let parsed = built_boom(&mods_dir, moved);
    assert_eq!(
        catalog_of(&parsed.entries[1].body),
        catalog_of(&original.entries[0].body)
    );
}

#[test]
fn skips_a_catalog_bin_of_another_class() {
    let dir = TempDir::new("wrongclass");
    let hash = catalog_bin(TftCategory::Boom).expect("boom").wad_hash;
    let game_dir = global_with(&dir, hash, &catalog_prop("TftMapSkin"));
    let mods_dir = dir.path().join("mods");

    let built = build_tft_mod(&game_dir, &mods_dir, &boom_swap(1, 77)).expect("build");
    assert_eq!(built, None);
    assert!(!mods_dir.join(TFT_MOD_FOLDER).exists());
}

#[test]
fn skips_when_the_global_archive_is_absent() {
    let dir = TempDir::new("noglobal");
    let mods_dir = dir.path().join("mods");
    let built =
        build_tft_mod(&dir.path().join("Game"), &mods_dir, &boom_swap(1, 77)).expect("build");
    assert_eq!(built, None);
}
