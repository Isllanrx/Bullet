use bullet_wad::hash::{prop_key_hash, wad_path_hash};
use bullet_wad::prop::{PropEntry, PropFile, parse_prop_file, serialize_prop_file};
use bullet_wad::writer::{WadWriter, optimal_raw};

use super::*;

pub(super) struct TempDir(PathBuf);

impl TempDir {
    pub(super) fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "bullet_tft_test_{tag}_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    pub(super) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0); // ignore-ok: best-effort test cleanup
    }
}

fn sample_prop(record_key: &str) -> Vec<u8> {
    let file = PropFile {
        version: 2,
        links: vec!["characters/pettftavatar/skins/root.bin".into()],
        entries: vec![PropEntry {
            class_hash: prop_key_hash("SkinCharacterDataProperties"),
            key_hash: prop_key_hash(record_key),
            body: vec![0, 0, 0, 0],
        }],
    };
    serialize_prop_file(&file).expect("valid prop")
}

pub(super) fn write_hashed_wad(path: &Path, entries: Vec<(u64, Vec<u8>)>) {
    let mut writer = WadWriter::default();
    for (hash, data) in entries {
        writer.insert(hash, optimal_raw(data).expect("encode"));
    }
    writer.write_to_file(path, &|| false).expect("write wad");
}

fn write_test_wad(path: &Path, entries: Vec<(&str, Vec<u8>)>) {
    write_hashed_wad(
        path,
        entries
            .into_iter()
            .map(|(p, data)| (wad_path_hash(p), data))
            .collect(),
    );
}

#[test]
fn builds_tft_mod_remapping_the_tactician_bin() {
    let dir = TempDir::new("tactician");
    let game_dir = dir.path().join("Game");
    let mods_dir = dir.path().join("mods");

    let target_tactician = "data/characters/petpenguknight/skins/skin12.bin";
    write_test_wad(
        &game_dir.join("DATA/FINAL/Companions.wad.client"),
        vec![(
            target_tactician,
            sample_prop("characters/petpenguknight/skins/skin12"),
        )],
    );

    let loadout = TftLoadout {
        tactician: Some(TftSwap {
            donor_id: 1,
            donor_path: DEFAULT_TACTICIAN_DONOR.into(),
            target_id: 12,
            target_path: target_tactician.into(),
            name: "Chibi Pengu".into(),
        }),
        ..TftLoadout::default()
    };

    let built = build_tft_mod(&game_dir, &mods_dir, &loadout).expect("build ok");
    assert_eq!(built.as_deref(), Some(TFT_MOD_FOLDER));

    let mod_root = mods_dir.join(TFT_MOD_FOLDER);
    assert!(mod_root.join("META/info.json").is_file());

    let remapped = std::fs::read(
        mod_root
            .join("WAD/Companions.wad.client")
            .join(DEFAULT_TACTICIAN_DONOR),
    )
    .expect("remapped tactician bin");
    let parsed = parse_prop_file(&remapped).expect("valid remapped prop");
    assert_eq!(
        parsed.entries[0].key_hash,
        prop_key_hash("characters/pettftavatar/skins/skin1")
    );
}

#[test]
fn rejects_path_traversal_and_cleans_empty_loadout() {
    let dir = TempDir::new("hostile");
    let game_dir = dir.path().join("Game");
    let mods_dir = dir.path().join("mods");

    let hostile = TftLoadout {
        tactician: Some(TftSwap {
            donor_id: 1,
            donor_path: "../outside.bin".into(),
            target_id: 2,
            target_path: "data/characters/pet/skins/skin1.bin".into(),
            name: "Hostile".into(),
        }),
        ..TftLoadout::default()
    };
    let built = build_tft_mod(&game_dir, &mods_dir, &hostile).expect("no error");
    assert_eq!(built, None);
    assert!(!mods_dir.join(TFT_MOD_FOLDER).exists());
}
