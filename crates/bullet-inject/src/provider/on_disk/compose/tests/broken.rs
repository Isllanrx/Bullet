use super::*;
use crate::error::InjectError;

const LUX: u64 = 0x5EED_0000_0000_0099;

fn add_broken_mod(fixture: &Fixture, name: &str, champion: &str, hash: u64) {
    let archive = format!("{champion}.wad.client");
    let data = fixture.game().join("DATA/FINAL/Champions");
    game_archive(&data.join(&archive), &[hash]);
    add_mod(fixture, name, &archive, hash);
    std::fs::remove_file(fixture.mods().join(name).join("META/info.json")).expect("info");
}

fn try_plan(fixture: &Fixture, mods: &[&str]) -> Result<Planned, InjectError> {
    let store = fixture.0.join("plans");
    let names: Vec<String> = mods.iter().map(|name| (*name).to_owned()).collect();
    let (game, folder) = (fixture.game(), fixture.mods());
    let cancel = AtomicBool::new(false);
    plan_or_load(Some(&store), &game, &folder, &names, &cancel)
}

#[test]
fn a_mod_that_cannot_be_planned_is_left_out_and_the_others_apply() {
    let fixture = setup("broken_part");
    add_broken_mod(&fixture, "broken", "Lux", LUX);
    let mods = ["skin", "broken", "map"];
    let planned = try_plan(&fixture, &mods).expect("the other mods apply");
    assert_eq!(planned.patch.slot_count(), 2);
    let store = fixture.0.join("plans");
    planned.origin.keep_now(Some(&store));
    assert_eq!(files_in(&store), 2, "no plan of the whole list is kept");
    let again = try_plan(&fixture, &mods).expect("again");
    assert_eq!(again.origin.read.len(), 2);
    assert_eq!(again.patch.slot_count(), 2);
}

#[test]
fn when_no_mod_can_be_planned_the_error_is_returned() {
    let fixture = setup("all_broken");
    add_broken_mod(&fixture, "broken", "Lux", LUX);
    add_broken_mod(&fixture, "worse", "Ahri", LUX + 1);
    let Err(error) = try_plan(&fixture, &["broken", "worse"]) else {
        panic!("nothing could be planned");
    };
    assert!(error.to_string().contains("mod 'broken'"), "{error}");
}
