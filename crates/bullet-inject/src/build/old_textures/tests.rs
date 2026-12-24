use super::*;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use bullet_wad::hash::mount_name;
use bullet_wad::prop::tree::{Field, Value, write_fields};
use bullet_wad::prop::{FIELD_STRING, PropEntry, PropFile, serialize_prop_file};
use bullet_wad::{WadFile, WadWriter, tex_to_dds};

use crate::build::overlay_builder::{OverlayEntry, plan_entries};

pub(super) struct Install(pub(super) PathBuf);

impl Install {
    pub(super) fn new(name: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("bullet_old_tex_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir); // ignore-ok: fixture may not exist yet
        std::fs::create_dir_all(dir.join("mods/old/META")).expect("mod");
        std::fs::write(dir.join("mods/old/META/info.json"), "{}").expect("info");
        Self(dir)
    }

    fn game_wad(&self, relpath: &str, files: &[(&str, Vec<u8>)]) {
        write_wad(&self.0.join("Game/DATA/FINAL").join(relpath), files);
    }

    fn mod_wad(&self, name: &str, files: &[(&str, Vec<u8>)]) {
        write_wad(&self.0.join("mods/old/WAD").join(name), files);
    }

    pub(super) fn plan_with(&self, game: &Path) -> BTreeMap<u64, OverlayEntry> {
        let mods = ["old".to_owned()];
        plan_entries(game, &self.0.join("mods"), &mods, &AtomicBool::new(false))
            .expect("plan")
            .into_iter()
            .map(|entry| (entry.path_hash, entry))
            .collect()
    }

    fn plan(&self) -> BTreeMap<u64, Vec<u8>> {
        self.plan_with(&self.0.join("Game"))
            .into_iter()
            .map(|(hash, entry)| (hash, entry.decoded().expect("decoded")))
            .collect()
    }
}

impl Drop for Install {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0); // ignore-ok: fixture cleanup
    }
}

fn write_wad(path: &Path, files: &[(&str, Vec<u8>)]) {
    let mut writer = WadWriter::default();
    for (name, bytes) in files {
        writer.insert(
            wad_path_hash(name),
            optimal_raw(bytes.clone()).expect("pack"),
        );
    }
    std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
    std::fs::write(path, writer.to_bytes().expect("wad")).expect("write");
}

fn bin(links: &[&str], texts: &[&str]) -> Vec<u8> {
    let fields: Vec<Field> = (1u32..)
        .zip(texts)
        .map(|(name, text)| {
            let mut bytes = u16::try_from(text.len())
                .expect("short")
                .to_le_bytes()
                .to_vec();
            bytes.extend_from_slice(text.as_bytes());
            let kind = FIELD_STRING;
            Field {
                name,
                value: Value::Raw { kind, bytes },
            }
        })
        .collect();
    serialize_prop_file(&PropFile {
        version: 3,
        links: links.iter().map(|link| (*link).to_owned()).collect(),
        entries: vec![PropEntry {
            class_hash: 0x9B67,
            key_hash: 1,
            body: write_fields(&fields).expect("fields"),
        }],
    })
    .expect("bin")
}

fn tex(fill: u8) -> Vec<u8> {
    let mut tex = b"TEX\0\x08\0\x08\0\x01\x0C\0\x01".to_vec();
    tex.extend((0..64 + 16 * 3).map(|at: u8| at ^ fill));
    tex
}

fn dds(fill: u8) -> Vec<u8> {
    tex_to_dds(&tex(fill)).expect("dds")
}

fn cube_map() -> Vec<u8> {
    let mut dds = dds(9);
    dds[112..116].copy_from_slice(&0xFE00u32.to_le_bytes());
    dds
}

const SKIN: &str = "data/characters/zed/skins/skin0.bin";
const BODY: &str = "assets/characters/zed/skins/base/zed_base_tx_cm";
const ZED: &str = "Champions/Zed.wad.client";

fn file(stem: &str, extension: &str) -> String {
    format!("{stem}.{extension}")
}

fn zed(name: &str) -> Install {
    let install = Install::new(name);
    install.game_wad(
        ZED,
        &[
            (
                SKIN,
                bin(
                    &[],
                    &["ASSETS/Characters/Zed/Skins/Base/Zed_Base_TX_CM.tex"],
                ),
            ),
            (&file(BODY, "tex"), tex(1)),
            ("assets/still.dds", dds(2)),
        ],
    );
    install
}

#[test]
fn an_old_texture_only_mod_reaches_the_name_the_game_now_asks_for() {
    let install = zed("renamed");
    install.mod_wad("Zed.wad.client", &[(&file(BODY, "dds"), dds(7))]);
    assert_eq!(
        install.plan(),
        BTreeMap::from([(wad_path_hash(&file(BODY, "tex")), tex(7))])
    );
}

#[test]
fn names_are_found_in_linked_bins_companions_and_map_geometry() {
    let install = Install::new("closure");
    let [linked, shadow, ground] = ["assets/linked", "assets/shadow", "assets/ground"];
    install.game_wad(
        ZED,
        &[
            (
                SKIN,
                bin(&["DATA/Zed_Multi.bin"], &["ZedShadow", "Unknown Text"]),
            ),
            ("data/zed_multi.bin", bin(&[], &["ASSETS/Linked.tex"])),
            (
                "data/characters/zedshadow/skins/skin3.bin",
                bin(&[], &["ASSETS/Shadow.tex"]),
            ),
            (&file(linked, "tex"), tex(1)),
            (&file(shadow, "tex"), tex(2)),
        ],
    );
    install.game_wad(
        "Maps/Shipping/Map11.wad.client",
        &[
            (
                "data/maps/shipping/map11/map11.bin",
                bin(&[], &["Maps/MapGeometry/Map11/Base"]),
            ),
            (
                "data/maps/mapgeometry/map11/base.materials.bin",
                bin(&[], &["ASSETS/Ground.tex"]),
            ),
            (&file(ground, "tex"), tex(3)),
        ],
    );
    install.mod_wad(
        "Zed.wad.client",
        &[
            (&file(linked, "dds"), dds(11)),
            (&file(shadow, "dds"), dds(12)),
        ],
    );
    install.mod_wad("Map11.wad.client", &[(&file(ground, "dds"), dds(13))]);
    assert_eq!(
        install.plan(),
        BTreeMap::from([
            (wad_path_hash(&file(linked, "tex")), tex(11)),
            (wad_path_hash(&file(shadow, "tex")), tex(12)),
            (wad_path_hash(&file(ground, "tex")), tex(13)),
        ])
    );
}

#[test]
fn a_folder_mod_brings_its_own_names_for_any_game_wad() {
    let install = Install::new("folder");
    install.game_wad(
        "UI.wad.client",
        &[("assets/ux/bar.tex", tex(1)), ("x", vec![1])],
    );
    let folder = install.0.join("mods/old/WAD/UI.wad.client/ASSETS/UX");
    std::fs::create_dir_all(&folder).expect("folder");
    std::fs::write(folder.join("Bar.DDS"), dds(5)).expect("texture");
    std::fs::write(folder.join("Gone.dds"), dds(6)).expect("texture");
    let plan = install.plan_with(&install.0.join("Game"));
    assert_eq!(
        plan.values()
            .map(|entry| (entry.path.as_deref(), entry.decoded()))
            .collect::<HashSet<_>>(),
        HashSet::from([
            (Some("ASSETS/UX/Bar.tex"), Some(tex(5))),
            (Some("ASSETS/UX/Gone.dds"), Some(dds(6))),
        ])
    );
}

#[test]
fn textures_the_mod_or_the_game_still_uses_stay_where_they_are() {
    let install = zed("kept");
    let old = file(BODY, "dds");
    let keeps: [Vec<(&str, Vec<u8>)>; 4] = [
        vec![("assets/still.dds", dds(7)), ("assets/nobody.dds", dds(8))],
        vec![(SKIN, bin(&[], &[&old])), (&old, dds(7))],
        vec![
            (&old, dds(7)),
            (
                "assets/characters/zed/skins/base/zed_base_tx_cm.tex",
                tex(8),
            ),
        ],
        vec![(&old, dds(7)), ("data/own.bin", b"PROP broken".to_vec())],
    ];
    for files in keeps {
        install.mod_wad("Zed.wad.client", &files);
        let expected: BTreeMap<u64, Vec<u8>> = files
            .iter()
            .map(|(name, bytes)| (wad_path_hash(name), bytes.clone()))
            .collect();
        assert_eq!(install.plan(), expected);
    }
}

#[test]
fn a_texture_that_cannot_be_converted_stays_out_and_the_rest_of_the_mod_is_planned() {
    let install = zed("refused");
    install.mod_wad(
        "Zed.wad.client",
        &[
            (&file(BODY, "dds"), cube_map()),
            ("assets/still.dds", dds(7)),
        ],
    );
    assert_eq!(
        install.plan(),
        BTreeMap::from([(wad_path_hash("assets/still.dds"), dds(7))])
    );
}

fn convert_against_a_missing_game_wad(name: &str, files: &[(&str, Vec<u8>)]) -> (bool, u64) {
    let install = zed(name);
    install.mod_wad("Zed.wad.client", files);
    let wad = WadFile::open(&install.0.join("mods/old/WAD/Zed.wad.client")).expect("mod");
    let mut entries: Entries = wad
        .toc()
        .map(|entry| {
            let bytes = wad.read(entry.path_hash).expect("read").expect("entry");
            (entry.path_hash, optimal_raw(bytes).expect("pack"))
        })
        .collect();
    let before: Vec<u64> = entries.keys().copied().collect();
    let mut names = vec![
        wad_path_hash(&file(BODY, "tex")),
        wad_path_hash("assets/still.dds"),
    ];
    names.sort_unstable();
    let mount = mount_name("Zed.wad.client");
    let gone = GameWad {
        relpath: PathBuf::from(ZED),
        path: install.0.join("gone.wad.client"),
        names,
    };
    let game = BTreeMap::from([(mount.clone(), gone)]);
    stats::begin();
    let mounts = [(&mount, &mut entries, &mut Paths::new())];
    convert(&game, "old", mounts.into_iter(), &AtomicBool::new(false)).expect("convert");
    let unread = stats::finish().failures(Failure::GameRead);
    (entries.keys().copied().eq(before), unread)
}

#[test]
fn the_game_is_read_only_for_a_mod_with_a_texture_nobody_names() {
    let current = [("assets/still.dds", dds(7)), ("assets/new.tex", tex(8))];
    assert_eq!(
        convert_against_a_missing_game_wad("unread", &current),
        (true, 0)
    );
    let old = file(BODY, "dds");
    let named = [(SKIN, bin(&[], &[&old])), (old.as_str(), dds(7))];
    assert_eq!(
        convert_against_a_missing_game_wad("named", &named),
        (true, 0)
    );
    let unnamed = [(old.as_str(), dds(7))];
    assert_eq!(
        convert_against_a_missing_game_wad("missing", &unnamed),
        (true, 1),
        "an unread game WAD is reported, so the plan is not kept"
    );
}

#[test]
fn a_cancelled_plan_stops_while_the_names_are_read() {
    let install = zed("cancelled");
    install.mod_wad("Zed.wad.client", &[(&file(BODY, "dds"), dds(7))]);
    let game = crate::build::overlay_builder::get_or_index_game(&install.0.join("Game"));
    let mount = "zed".to_owned();
    let old = optimal_raw(dds(7)).expect("pack");
    let mut entries = Entries::from([(wad_path_hash(&file(BODY, "dds")), old)]);
    let mounts = [(&mount, &mut entries, &mut Paths::new())];
    let stopped = convert(
        &game.expect("index"),
        "old",
        mounts.into_iter(),
        &AtomicBool::new(true),
    );
    assert!(matches!(stopped, Err(InjectError::Cancelled)));
}
