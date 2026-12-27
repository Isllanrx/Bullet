use std::path::Path;
use std::sync::atomic::AtomicBool;

use super::super::plan::{Planned, plan_or_load};
use super::super::warm::{WarmOutcome, plan_ahead};
use super::super::warm_tests::{Fixture, files_in, noise, same_slots, seed, wad, wad_many};
use crate::build::wadalign::WadAlignPatch;
use crate::build::wadalign::borrow::UNLOADED_DONOR_PATHS;
use bullet_wad::hash::wad_path_hash;
use bullet_wad::prop::{PropEntry, PropFile, serialize_prop_file};

const ZED: u64 = 0x5EED_0000_0000_0042;
const MAP: u64 = 0x5EED_0000_0000_0077;

fn game_archive(path: &Path, hashes: &[u64]) {
    let files = hashes.iter().map(|hash| {
        let original = noise(6000, seed().wrapping_add(u128::from(*hash)));
        let frame = zstd::bulk::compress(&original, 3).expect("compress");
        (*hash, frame, original.len())
    });
    wad_many(path, 3, files.collect());
}

fn add_mod(fixture: &Fixture, name: &str, archive: &str, hash: u64) {
    let folder = fixture.mods().join(name);
    std::fs::create_dir_all(folder.join("META")).expect("meta");
    std::fs::write(folder.join("META/info.json"), "{}").expect("info");
    let mut bytes = noise(64, seed().wrapping_add(u128::from(hash)));
    bytes.resize(1500, 0x5A);
    let files = vec![(hash, bytes, 1500)];
    wad_many(&folder.join("WAD").join(archive), 0, files);
}

fn setup(name: &str) -> Fixture {
    let fixture = Fixture::new(name);
    let data = fixture.game().join("DATA/FINAL");
    game_archive(&data.join("Champions/Zed.wad.client"), &[ZED, ZED + 1]);
    game_archive(&data.join("Champions/Zed.en_US.wad.client"), &[ZED + 9]);
    game_archive(
        &data.join("Maps/Shipping/Map11.wad.client"),
        &[MAP, MAP + 1],
    );
    std::fs::write(fixture.game().join("League of Legends.exe"), b"exe").expect("exe");
    add_mod(&fixture, "skin", "Zed.wad.client", ZED);
    add_mod(&fixture, "map", "Map11.wad.client", MAP);
    fixture
}

fn plan(fixture: &Fixture, stored: bool, mods: &[&str]) -> Planned {
    let store = fixture.0.join("plans");
    let names: Vec<String> = mods.iter().map(|name| (*name).to_owned()).collect();
    plan_or_load(
        stored.then_some(store.as_path()),
        &fixture.game(),
        &fixture.mods(),
        &names,
        &AtomicBool::new(false),
    )
    .expect("plan")
}

fn warm(fixture: &Fixture, mods: &[&str]) -> WarmOutcome {
    let names: Vec<String> = mods.iter().map(|name| (*name).to_owned()).collect();
    let store = fixture.0.join("plans");
    let cancel = AtomicBool::new(false);
    let (game, folder) = (fixture.game(), fixture.mods());
    plan_ahead(Some(&store), &game, &folder, &names, &cancel)
        .expect("warm")
        .0
}

#[test]
fn a_map_added_to_a_ready_skin_uses_both_kept_plans() {
    let fixture = setup("parts");
    warm(&fixture, &["skin"]);
    warm(&fixture, &["map"]);
    let both = plan(&fixture, true, &["skin", "map"]);
    assert!(both.origin.is_kept(), "nothing is planned again");
    let joint = plan(&fixture, false, &["skin", "map"]).patch;
    assert_eq!(joint.slot_count(), 2);
    let joint = WadAlignPatch {
        key: both.patch.key,
        wads: joint.wads.clone(),
    };
    assert!(same_slots(&both.patch, &joint), "same bytes as one plan");
}

#[test]
fn a_warm_up_of_a_combination_keeps_one_plan_for_each_mod() {
    let fixture = setup("split");
    assert!(matches!(
        warm(&fixture, &["skin", "map"]),
        WarmOutcome::Done(report) if report.kept && !report.reused && report.placed == 2
    ));
    assert_eq!(files_in(&fixture.0.join("plans")), 2);
    for mods in [&["skin"][..], &["map"], &["skin", "map"], &["map", "skin"]] {
        assert!(plan(&fixture, true, mods).origin.is_kept(), "{mods:?}");
    }
}

#[test]
fn only_the_mod_without_a_plan_is_planned() {
    let fixture = setup("missing");
    warm(&fixture, &["skin"]);
    let both = plan(&fixture, true, &["skin", "map"]);
    assert_eq!((both.origin.read.len(), both.origin.fresh.len()), (1, 1));
    assert_eq!((both.entries, both.patch.slot_count()), (1, 2));
}

#[test]
fn mods_that_touch_the_same_champion_are_planned_together() {
    let fixture = setup("same_archive");
    add_mod(&fixture, "effects", "Zed.wad.client", ZED + 1);
    add_mod(&fixture, "voice", "Zed.en_US.wad.client", ZED + 9);
    warm(&fixture, &["skin"]);
    for (other, slots) in [("effects", 2), ("voice", 2)] {
        let planned = plan(&fixture, true, &["skin", other]);
        assert!(planned.origin.read.is_empty(), "{other}");
        assert_eq!(planned.patch.slot_count(), slots, "{other}");
    }
    let three = plan(&fixture, true, &["skin", "effects", "map"]);
    assert_eq!((three.origin.fresh.len(), three.patch.slot_count()), (2, 3));
}

#[test]
fn two_mods_with_the_same_path_keep_the_order_of_the_list() {
    let fixture = setup("same_path");
    let map = "DATA/FINAL/Maps/Shipping/Map11.wad.client";
    game_archive(&fixture.game().join(map), &[MAP, MAP + 1, ZED]);
    add_mod(&fixture, "other", "Map11.wad.client", ZED);
    warm(&fixture, &["skin"]);
    let planned = plan(&fixture, true, &["skin", "other"]);
    assert!(planned.origin.read.is_empty(), "the later mod must win");
}

#[test]
fn a_mod_that_changes_nothing_is_not_planned_every_time() {
    let fixture = setup("no_op");
    let path = "DATA/FINAL/Maps/Shipping/Map12.wad.client";
    let same = noise(6000, seed());
    let len = same.len();
    let frame = zstd::bulk::compress(&same, 3).expect("compress");
    wad(&fixture.game().join(path), 3, frame, len);
    let folder = fixture.mods().join("idle");
    std::fs::create_dir_all(folder.join("META")).expect("meta");
    std::fs::write(folder.join("META/info.json"), "{}").expect("info");
    wad(&folder.join("WAD/Map12.wad.client"), 0, same, len);
    warm(&fixture, &["map", "idle"]);
    assert!(plan(&fixture, true, &["map", "idle"]).origin.is_kept());
}

fn bin_naming(file: u64) -> Vec<u8> {
    let mut body = 1u16.to_le_bytes().to_vec();
    body.extend_from_slice(&0xAAAA_AAAAu32.to_le_bytes());
    body.push(18);
    body.extend_from_slice(&file.to_le_bytes());
    serialize_prop_file(&PropFile {
        version: 3,
        links: Vec::new(),
        entries: vec![PropEntry {
            class_hash: 0x1234_5678,
            key_hash: 0x90AB_CDEF,
            body,
        }],
    })
    .expect("bin")
}

fn add_large_mod(fixture: &Fixture, champion: &str) {
    let archive = format!("{champion}.wad.client");
    let skin = wad_path_hash(&format!("data/characters/{champion}/skins/skin0.bin"));
    let mesh = wad_path_hash(&format!("assets/characters/{champion}/large.bytes"));
    let game = fixture.game().join("DATA/FINAL/Champions");
    game_archive(&game.join(&archive), &[skin, mesh]);
    let folder = fixture.mods().join(champion);
    std::fs::create_dir_all(folder.join("META")).expect("meta");
    std::fs::write(folder.join("META/info.json"), "{}").expect("info");
    let large = noise(20_000, seed().wrapping_add(u128::from(mesh)));
    let bin = bin_naming(mesh);
    let files = vec![(skin, bin.clone(), bin.len()), (mesh, large, 20_000)];
    wad_many(&folder.join("WAD").join(archive), 0, files);
}

#[test]
fn a_plan_short_of_the_slots_another_mod_took_is_not_kept_as_its_own() {
    let fixture = setup("donors");
    let donor = noise(40_000, seed());
    let frame = zstd::bulk::compress(&donor, 3).expect("compress");
    wad_many(
        &fixture.game().join("DATA/FINAL/Global.wad.client"),
        3,
        vec![(wad_path_hash(UNLOADED_DONOR_PATHS[0]), frame, donor.len())],
    );
    add_large_mod(&fixture, "ahri");
    add_large_mod(&fixture, "jax");
    let alone = plan(&fixture, false, &["jax"]).patch;
    assert!(
        alone
            .wads
            .keys()
            .any(|wad| wad.ends_with("Global.wad.client")),
        "alone, the mod takes the only free slot"
    );
    warm(&fixture, &["ahri", "jax"]);
    let both = plan(&fixture, true, &["ahri", "jax"]);
    assert!(both.origin.is_kept(), "the pair is planned once");
    let again = plan(&fixture, true, &["jax"]).patch;
    assert_eq!(again.slot_count(), alone.slot_count());
    assert!(plan(&fixture, true, &["ahri"]).origin.is_kept());
}

#[test]
fn a_plan_that_left_a_champion_at_the_base_look_is_not_kept() {
    let fixture = setup("base_look");
    let skin0 = wad_path_hash("data/characters/ahri/skins/skin0.bin");
    let mesh = wad_path_hash("assets/characters/ahri/skins/base/ahri.skn");
    let data = fixture.game().join("DATA/FINAL/Champions/Ahri.wad.client");
    game_archive(&data, &[skin0, mesh]);
    let folder = fixture.mods().join("ahri");
    std::fs::create_dir_all(folder.join("META")).expect("meta");
    std::fs::write(folder.join("META/info.json"), "{}").expect("info");
    let files = vec![
        (skin0, noise(9_000, seed()), 9_000),
        (mesh, noise(1_500, seed().wrapping_add(1)), 1_500),
    ];
    wad_many(&folder.join("WAD/Ahri.wad.client"), 0, files);
    let other = vec![(ZED + 1, noise(1_500, seed().wrapping_add(2)), 1_500)];
    wad_many(&folder.join("WAD/Zed.wad.client"), 0, other);

    let outcome = warm(&fixture, &["ahri"]);

    assert!(
        matches!(&outcome, WarmOutcome::Done(report) if report.placed == 1 && !report.kept),
        "{outcome:?}"
    );
    assert_eq!(files_in(&fixture.0.join("plans")), 0);
}

mod broken;
mod late;
