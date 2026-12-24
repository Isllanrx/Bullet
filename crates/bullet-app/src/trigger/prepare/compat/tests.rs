use super::*;
use bullet_wad::hash::{content_checksum, wad_path_hash};
use bullet_wad::prop::tree::{Field, Value, parse_fields, write_fields};
use bullet_wad::prop::{PropEntry, PropFile, parse_prop_file, serialize_prop_file};
use bullet_wad::writer::{Payload, WadWriter, WriterEntry};
use std::path::PathBuf;

const SKIN0: &str = "data/characters/zed/skins/skin0.bin";
const ROOT: &str = "DATA/Characters/Zed/Zed.bin";
const GLOW: &str = "ASSETS/Characters/Zed/Glow.tex";

struct Fixture {
    root: PathBuf,
    game: PathBuf,
    mods: PathBuf,
}

impl Fixture {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "bullet_compat_{name}_{}_{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&root); // ignore-ok: fixture may not exist yet
        let game = root.join("Game");
        write_wad(
            &game.join("DATA/FINAL/Champions/Zed.wad.client"),
            &[
                (wad_path_hash(SKIN0), bin(ROOT, GLOW)),
                (wad_path_hash(ROOT), bin(ROOT, GLOW)),
                (wad_path_hash(GLOW), b"TEX\0".to_vec()),
            ],
        );
        Self {
            game,
            mods: root.join("mods"),
            root,
        }
    }

    fn stage(&self, name: &str, link: &str, asset: &str) -> PathBuf {
        let wad = self.mods.join(name).join("WAD/Zed.wad.client");
        write_wad(&wad, &[(wad_path_hash(SKIN0), bin(link, asset))]);
        wad
    }

    fn kept(&self, name: &str) -> bool {
        let kept = drop_incompatible_mods(vec![name.to_owned()], &self.mods, &self.game);
        kept == [name.to_owned()]
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root); // ignore-ok: fixture cleanup
    }
}

fn write_wad(path: &Path, entries: &[(u64, Vec<u8>)]) {
    let mut writer = WadWriter::default();
    for (hash, bytes) in entries {
        writer.insert(
            *hash,
            WriterEntry {
                kind: 0,
                subchunk_count: 0,
                first_subchunk: 0,
                uncompressed_size: bytes.len() as u64,
                checksum: content_checksum(bytes),
                payload: Payload::Memory(bytes.clone().into()),
            },
        );
    }
    std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
    std::fs::write(path, writer.to_bytes().expect("wad")).expect("write");
}

fn bin(link: &str, asset: &str) -> Vec<u8> {
    let mut text = u16::try_from(asset.len())
        .expect("short")
        .to_le_bytes()
        .to_vec();
    text.extend_from_slice(asset.as_bytes());
    let field = Field {
        name: 1,
        value: Value::Raw {
            kind: 16,
            bytes: text,
        },
    };
    serialize_prop_file(&PropFile {
        version: 3,
        links: vec![link.to_owned()],
        entries: vec![PropEntry {
            class_hash: 1,
            key_hash: 2,
            body: write_fields(&[field]).expect("fields"),
        }],
    })
    .expect("prop")
}

fn asset_in(wad: &Path) -> String {
    let bytes = bullet_wad::WadFile::open(wad)
        .expect("open")
        .read(wad_path_hash(SKIN0))
        .expect("read")
        .expect("skin0");
    let prop = parse_prop_file(&bytes).expect("prop");
    let fields = parse_fields(&prop.entries[0].body).expect("fields");
    match &fields[0].value {
        Value::Raw { bytes, .. } => String::from_utf8_lossy(&bytes[2..]).into_owned(),
        other => panic!("not a string: {other:?}"),
    }
}

fn scramble(path: &Path, keep_its_stamp: bool) {
    let meta = std::fs::metadata(path).expect("meta");
    let len = usize::try_from(meta.len()).expect("len");
    std::fs::write(path, vec![0xAAu8; len]).expect("scramble");
    let mut stamp = meta.modified().expect("mtime");
    if !keep_its_stamp {
        stamp += std::time::Duration::from_secs(5);
    }
    std::fs::File::options()
        .write(true)
        .open(path)
        .expect("open")
        .set_modified(stamp)
        .expect("stamp");
}

#[test]
fn a_mod_whose_links_are_fine_still_gets_its_stale_assets_repaired() {
    let at = Fixture::new("assets");
    let wad = at.stage("cm_old", ROOT, "ASSETS/Characters/Zed/Glow.dds");
    assert!(at.kept("cm_old"));
    assert_eq!(asset_in(&wad), GLOW);
}

#[test]
fn an_asset_found_nowhere_is_no_reason_to_drop_the_mod() {
    let at = Fixture::new("missing");
    let wad = at.stage("cm_missing", ROOT, "ASSETS/Characters/Zed/Gone.tex");
    let before = std::fs::read(&wad).expect("wad");
    assert!(at.kept("cm_missing"));
    assert_eq!(std::fs::read(&wad).expect("wad"), before);
}

#[test]
fn an_unchanged_mod_is_not_read_again_until_it_the_game_or_the_record_changes() {
    let at = Fixture::new("record");
    let wad = at.stage("cm_lost", "DATA/Characters/Zed/Gone.bin", GLOW);
    assert!(!at.kept("cm_lost"), "the link resolves nowhere");

    scramble(&wad, true);
    assert!(
        !at.kept("cm_lost"),
        "the remembered verdict answers without opening the WAD"
    );

    let record = at.mods.with_file_name("mods_checked.json");
    let saved = std::fs::read(&record).expect("record");
    std::fs::write(&record, b"{damaged").expect("damage");
    assert!(
        at.kept("cm_lost"),
        "without a readable record the WAD is read, and an unreadable WAD is no evidence of damage"
    );

    std::fs::write(&record, &saved).expect("record back");
    assert!(!at.kept("cm_lost"));
    write_wad(
        &at.game.join("DATA/FINAL/Champions/Ahri.wad.client"),
        &[(5, b"new patch".to_vec())],
    );
    assert!(at.kept("cm_lost"), "another game: checked again");

    std::fs::remove_file(at.game.join("DATA/FINAL/Champions/Ahri.wad.client")).expect("remove");
    std::fs::write(&record, &saved).expect("record back");
    assert!(!at.kept("cm_lost"));
    scramble(&wad, false);
    assert!(at.kept("cm_lost"), "another mod file: checked again");
}
