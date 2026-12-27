use super::super::tests::{TempDir, game, make_mod, write_wad};
use super::*;

fn planned(game: &Path, mods: &Path, names: &[&str]) -> Result<Vec<(String, u64)>, InjectError> {
    let names: Vec<String> = names.iter().map(|n| (*n).to_owned()).collect();
    Ok(plan_entries(game, mods, &names, &AtomicBool::new(false))?
        .into_iter()
        .map(|e| {
            let wad = e.wad_relpath.file_name().expect("name").to_string_lossy();
            (wad.into_owned(), e.path_hash)
        })
        .collect())
}

fn good_mod(mods: &Path) {
    write_wad(
        &make_mod(mods, "good").join("WAD/Zed.wad.client"),
        &[(1, b"new skin0")],
    );
}

fn only_zed() -> Vec<(String, u64)> {
    vec![("Zed.wad.client".to_owned(), 1)]
}

#[test]
fn a_mod_that_is_not_a_mod_does_not_take_the_others_down() {
    let root = TempDir::new("bad_mod");
    let game = game(&root.0);
    let mods = root.0.join("mods");
    good_mod(&mods);
    std::fs::create_dir_all(mods.join("empty")).expect("dir");

    assert_eq!(
        planned(&game, &mods, &["empty", "good", "gone"]).expect("the good mod is armed"),
        only_zed()
    );
    let alone = planned(&game, &mods, &["empty"]).expect_err("nothing is left");
    assert!(alone.to_string().contains("no META/info.json"), "{alone}");
}

#[test]
fn a_damaged_wad_and_a_mount_the_game_does_not_have_leave_the_rest_of_the_mod_armed() {
    let root = TempDir::new("bad_mount");
    let game = game(&root.0);
    let mods = root.0.join("mods");
    good_mod(&mods);
    let wads = mods.join("good").join("WAD");
    std::fs::write(wads.join("Broken.wad.client"), b"not a wad").expect("broken");
    write_wad(&wads.join("Nowhere.wad.client"), &[(4242, b"lost")]);
    let before = stats::failures_so_far(Failure::GameRead);

    assert_eq!(
        planned(&game, &mods, &["good"]).expect("the good mount is armed"),
        only_zed()
    );
    assert_eq!(
        stats::failures_so_far(Failure::GameRead),
        before,
        "a damaged file stays damaged, so the plan may be kept"
    );
}

#[cfg(windows)]
#[test]
fn a_wad_another_program_holds_is_left_out_and_the_plan_is_not_kept() {
    use std::os::windows::fs::OpenOptionsExt;
    let root = TempDir::new("held_wad");
    let game = game(&root.0);
    let mods = root.0.join("mods");
    good_mod(&mods);
    let held = mods.join("good").join("WAD").join("Shadow.wad.client");
    write_wad(&held, &[(9, b"new shadow")]);
    let lock = std::fs::File::options()
        .read(true)
        .share_mode(0)
        .open(&held)
        .expect("lock");
    let before = stats::failures_so_far(Failure::GameRead);

    assert_eq!(
        planned(&game, &mods, &["good"]).expect("the free WAD is armed"),
        only_zed()
    );
    assert!(stats::failures_so_far(Failure::GameRead) > before);
    drop(lock);
    assert_eq!(planned(&game, &mods, &["good"]).expect("plan").len(), 2);
}
