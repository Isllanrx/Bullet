use super::tests::{fantome, game, shared, skin0, temp, wad_bytes};

use bullet_wad::prop::serialize_prop_links;

use super::*;

#[test]
fn test_restoring_originals_puts_them_back_and_keeps_them_unrepaired() {
    let dir = temp("restore");
    let game_dir = game(&dir, &[shared(&[0, 1, 44])]);
    let root = dir.join("custom_mods");
    let archive = root.join("skins").join("Zed.fantome");
    fantome(&archive, &[shared(&[0, 1])]);
    let original = std::fs::read(&archive).expect("read");
    let state = dir.join("state");

    let first = repair_custom_mods(std::slice::from_ref(&root), &game_dir, &state, &|| false);
    assert_eq!(first.repaired, vec![archive.clone()]);

    let outcome = restore_originals(std::slice::from_ref(&root), &state);
    assert_eq!(
        outcome,
        RestoreOutcome {
            busy: false,
            restored: 1,
            failed: Vec::new()
        }
    );
    assert_eq!(std::fs::read(&archive).expect("read"), original);
    assert!(
        !state
            .join(ORIGINALS_DIR)
            .join("skins")
            .join("Zed.fantome")
            .exists()
    );

    let again = repair_custom_mods(std::slice::from_ref(&root), &game_dir, &state, &|| false);
    assert_eq!(again.kept_original, 1);
    assert!(again.repaired.is_empty());
    assert_eq!(std::fs::read(&archive).expect("read"), original);

    fantome(&archive, &[shared(&[0, 1]), shared(&[0, 1, 2])]);
    let replaced = repair_custom_mods(std::slice::from_ref(&root), &game_dir, &state, &|| false);
    assert_eq!(replaced.kept_original, 0);
    assert_eq!(replaced.checked, 1);
    let _ = std::fs::remove_dir_all(&dir); // ignore-ok: cleanup
}

#[test]
fn test_a_mod_replaced_after_its_repair_is_never_overwritten_by_restore() {
    let dir = temp("restore_replaced");
    let game_dir = game(&dir, &[shared(&[0, 1, 44])]);
    let root = dir.join("custom_mods");
    let archive = root.join("skins").join("Zed.fantome");
    fantome(&archive, &[shared(&[0, 1])]);
    let state = dir.join("state");
    repair_custom_mods(std::slice::from_ref(&root), &game_dir, &state, &|| false);

    fantome(&archive, &[shared(&[0, 1, 44]), shared(&[0, 1, 44])]);
    let newer = std::fs::read(&archive).expect("read");
    let outcome = restore_originals(std::slice::from_ref(&root), &state);
    assert_eq!(outcome.restored, 0);
    assert_eq!(std::fs::read(&archive).expect("read"), newer);
    let _ = std::fs::remove_dir_all(&dir); // ignore-ok: cleanup
}

#[test]
fn test_a_kept_original_stays_kept_after_a_new_game_version() {
    let dir = temp("kept_patch");
    let game_dir = game(&dir, &[shared(&[0, 1, 44])]);
    let root = dir.join("custom_mods");
    let archive = root.join("skins").join("Zed.fantome");
    fantome(&archive, &[shared(&[0, 1])]);
    let state = dir.join("state");
    repair_custom_mods(std::slice::from_ref(&root), &game_dir, &state, &|| false);
    assert_eq!(
        restore_originals(std::slice::from_ref(&root), &state).restored,
        1
    );

    std::fs::write(
        game_dir.join(bullet_platform::game_version::GAME_EXES[0]),
        b"patched exe",
    )
    .expect("exe");
    let report = repair_custom_mods(std::slice::from_ref(&root), &game_dir, &state, &|| false);
    assert_eq!(report.kept_original, 1);
    assert!(report.repaired.is_empty());
    let _ = std::fs::remove_dir_all(&dir); // ignore-ok: cleanup
}

#[test]
fn test_restore_waits_for_a_running_check_and_a_check_waits_for_restore() {
    let dir = temp("restore_busy");
    let game_dir = game(&dir, &[shared(&[0, 1, 44])]);
    let root = dir.join("custom_mods");
    fantome(&root.join("skins").join("Zed.fantome"), &[shared(&[0, 1])]);
    let state = dir.join("state");

    let guard = ScanGuard::try_enter(&state).expect("guard");
    assert!(restore_originals(std::slice::from_ref(&root), &state).busy);
    assert!(!repair_custom_mods(std::slice::from_ref(&root), &game_dir, &state, &|| false).ran);
    drop(guard);
    assert!(repair_custom_mods(std::slice::from_ref(&root), &game_dir, &state, &|| false).ran);
    let _ = std::fs::remove_dir_all(&dir); // ignore-ok: cleanup
}

#[cfg(windows)]
#[test]
fn test_a_restore_that_cannot_put_a_file_back_reports_it_and_keeps_the_rest_consistent() {
    let dir = temp("restore_fail");
    let game_dir = game(&dir, &[shared(&[0, 1, 44])]);
    let root = dir.join("custom_mods");
    let mod_dir = root.join("skins").join("ZedFolder");
    std::fs::create_dir_all(mod_dir.join("META")).expect("meta");
    std::fs::write(
        mod_dir.join("META").join("info.json"),
        br#"{"Name":"Zed Folder"}"#,
    )
    .expect("info");
    let wad = mod_dir.join("WAD").join("Zed.wad.client");
    std::fs::create_dir_all(wad.parent().expect("parent")).expect("dir");
    std::fs::write(
        &wad,
        wad_bytes(&[(skin0(), serialize_prop_links(&[shared(&[0, 1])], 3))]),
    )
    .expect("wad");
    let state = dir.join("state");
    repair_custom_mods(std::slice::from_ref(&root), &game_dir, &state, &|| false);

    let locked = {
        use std::os::windows::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&wad)
            .expect("lock")
    };
    let outcome = restore_originals(std::slice::from_ref(&root), &state);
    assert_eq!(outcome.restored, 0);
    assert_eq!(outcome.failed.len(), 1, "{outcome:?}");
    drop(locked);
    assert!(wad.is_file(), "the repaired file is never lost");
    assert_eq!(
        restore_originals(std::slice::from_ref(&root), &state).restored,
        1
    );
    let _ = std::fs::remove_dir_all(&dir); // ignore-ok: cleanup
}

#[cfg(windows)]
#[test]
fn a_restore_that_stopped_halfway_finishes_on_the_next_click() {
    let dir = temp("restore_half");
    let game_dir = game(&dir, &[shared(&[0, 1, 44])]);
    let root = dir.join("custom_mods");
    let mod_dir = root.join("skins").join("ZedFolder");
    std::fs::create_dir_all(mod_dir.join("META")).expect("meta");
    std::fs::create_dir_all(mod_dir.join("WAD")).expect("dir");
    std::fs::write(
        mod_dir.join("META").join("info.json"),
        br#"{"Name":"Zed Folder"}"#,
    )
    .expect("info");
    let wads = ["Zed.wad.client", "Zed.en_US.wad.client"].map(|n| mod_dir.join("WAD").join(n));
    let bytes = wad_bytes(&[(skin0(), serialize_prop_links(&[shared(&[0, 1])], 3))]);
    for wad in &wads {
        std::fs::write(wad, &bytes).expect("wad");
    }
    let state = dir.join("state");
    let roots = std::slice::from_ref(&root);
    repair_custom_mods(roots, &game_dir, &state, &|| false);
    for wad in &wads {
        assert_ne!(std::fs::read(wad).expect("read"), bytes, "repaired");
    }

    let locked = {
        use std::os::windows::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&wads[0])
            .expect("lock")
    };
    let half = restore_originals(roots, &state);
    drop(locked);
    assert_eq!((half.restored, half.failed.len()), (0, 1), "{half:?}");
    assert_eq!(std::fs::read(&wads[1]).expect("read"), bytes);

    assert_eq!(
        repair_custom_mods(roots, &game_dir, &state, &|| false).kept_original,
        1,
        "a scan in between leaves the mod alone"
    );
    let rest = restore_originals(roots, &state);
    assert_eq!((rest.restored, rest.failed.len()), (1, 0), "{rest:?}");
    assert_eq!(std::fs::read(&wads[0]).expect("read"), bytes);
    assert_eq!(restore_originals(roots, &state), RestoreOutcome::default());
    let _ = std::fs::remove_dir_all(&dir); // ignore-ok: cleanup
}

#[test]
fn test_restore_skips_compatible_mods_and_mods_whose_backup_is_gone() {
    let dir = temp("restore_skips");
    let game_dir = game(&dir, &[shared(&[0, 1, 44])]);
    let root = dir.join("custom_mods");
    fantome(
        &root.join("skins").join("Fine.fantome"),
        &[shared(&[0, 1, 44])],
    );
    let archive = root.join("skins").join("Zed.fantome");
    fantome(&archive, &[shared(&[0, 1])]);
    let mod_dir = root.join("skins").join("ZedFolder");
    std::fs::create_dir_all(mod_dir.join("META")).expect("meta");
    std::fs::write(
        mod_dir.join("META").join("info.json"),
        br#"{"Name":"Folder"}"#,
    )
    .expect("info");
    let folder_wad = mod_dir.join("WAD").join("Zed.wad.client");
    std::fs::create_dir_all(folder_wad.parent().expect("parent")).expect("dir");
    std::fs::write(
        &folder_wad,
        wad_bytes(&[(skin0(), serialize_prop_links(&[shared(&[0, 1])], 3))]),
    )
    .expect("wad");
    let state = dir.join("state");
    repair_custom_mods(std::slice::from_ref(&root), &game_dir, &state, &|| false);

    std::fs::remove_file(state.join(ORIGINALS_DIR).join("skins").join("Zed.fantome"))
        .expect("backup");
    std::fs::remove_file(
        state
            .join(ORIGINALS_DIR)
            .join("skins")
            .join("ZedFolder")
            .join("WAD")
            .join("Zed.wad.client"),
    )
    .expect("folder backup");
    let outcome = restore_originals(std::slice::from_ref(&root), &state);
    assert_eq!(outcome.restored, 0);
    assert!(outcome.failed.is_empty());
    let _ = std::fs::remove_dir_all(&dir); // ignore-ok: cleanup
}

fn backup_of(state: &Path) -> Vec<u8> {
    std::fs::read(state.join(ORIGINALS_DIR).join("skins").join("Zed.fantome")).expect("backup")
}

fn check_mods(root: &Path, game_dir: &Path, state: &Path) -> RepairReport {
    repair_custom_mods(&[root.to_path_buf()], game_dir, state, &|| false)
}

fn repaired_once(name: &str) -> (PathBuf, PathBuf, PathBuf, PathBuf, Vec<u8>) {
    let dir = temp(name);
    let game_dir = game(&dir, &[shared(&[0, 1, 44])]);
    let root = dir.join("custom_mods");
    let archive = root.join("skins").join("Zed.fantome");
    fantome(&archive, &[shared(&[0, 1])]);
    let original = std::fs::read(&archive).expect("read");
    let state = dir.join("state");
    check_mods(&root, &game_dir, &state);
    (dir, game_dir, root, archive, original)
}

fn edit_verdicts(state: &Path, edit: impl FnOnce(&mut serde_json::Map<String, serde_json::Value>)) {
    let path = state.join(VERDICTS_FILE);
    let mut json: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).expect("verdicts")).expect("json");
    edit(json.as_object_mut().expect("object"));
    std::fs::write(&path, serde_json::to_vec(&json).expect("json")).expect("write");
}

#[test]
fn test_the_authors_original_survives_a_second_repair() {
    let (dir, _, root, archive, original) = repaired_once("twice");
    let state = dir.join("state");
    let game_dir = game(&dir, &[shared(&[0, 1, 44, 45])]);

    let second = check_mods(&root, &game_dir, &state);
    assert_eq!(second.repaired, vec![archive.clone()]);
    assert_eq!(backup_of(&state), original);
    assert_eq!(
        restore_originals(std::slice::from_ref(&root), &state).restored,
        1
    );
    assert_eq!(std::fs::read(&archive).expect("read"), original);
    let _ = std::fs::remove_dir_all(&dir); // ignore-ok: cleanup
}

#[test]
fn test_a_repair_that_is_no_longer_needed_gives_the_original_back() {
    let (dir, _, root, archive, original) = repaired_once("undone");
    let state = dir.join("state");
    let game_dir = game(&dir, &[shared(&[0, 1])]);

    let second = check_mods(&root, &game_dir, &state);
    assert!(second.repaired.is_empty() && second.incompatible.is_empty());
    assert_eq!(std::fs::read(&archive).expect("read"), original);
    let _ = std::fs::remove_dir_all(&dir); // ignore-ok: cleanup
}

#[test]
fn test_a_replaced_mod_is_the_new_original_and_the_older_one_is_kept_aside() {
    let (dir, game_dir, root, archive, first) = repaired_once("replaced_again");
    let state = dir.join("state");
    fantome(&archive, &[shared(&[0, 44])]);
    let newer = std::fs::read(&archive).expect("read");

    assert_eq!(check_mods(&root, &game_dir, &state).repaired.len(), 1);
    assert_eq!(backup_of(&state), newer);
    let aside = files_in(&state.join("mod_originals_replaced")).expect("aside");
    assert_eq!(aside.len(), 1, "{aside:?}");
    assert_eq!(std::fs::read(&aside[0]).expect("read"), first);
    let _ = std::fs::remove_dir_all(&dir); // ignore-ok: cleanup
}

#[test]
fn test_verdicts_of_an_older_release_still_protect_the_original() {
    let (dir, _, root, _, original) = repaired_once("legacy");
    let state = dir.join("state");
    edit_verdicts(&state, |json| {
        json.remove("written");
        json.remove("revision");
    });
    let game_dir = game(&dir, &[shared(&[0, 1, 44, 45])]);

    check_mods(&root, &game_dir, &state);
    assert_eq!(backup_of(&state), original);
    let _ = std::fs::remove_dir_all(&dir); // ignore-ok: cleanup
}

#[test]
fn test_a_new_revision_of_the_repair_rules_checks_every_mod_again() {
    let (dir, game_dir, root, _, original) = repaired_once("revision");
    let state = dir.join("state");
    assert_eq!(check_mods(&root, &game_dir, &state).checked, 0);
    edit_verdicts(&state, |json| {
        json.insert("revision".into(), 0.into());
    });

    assert_eq!(check_mods(&root, &game_dir, &state).checked, 1);
    assert_eq!(backup_of(&state), original);
    let _ = std::fs::remove_dir_all(&dir); // ignore-ok: cleanup
}

#[test]
fn test_the_repair_button_forgets_verdicts_but_not_which_files_bullet_wrote() {
    let (dir, game_dir, root, _, original) = repaired_once("button");
    let state = dir.join("state");
    forget_verdicts(&state);
    let again = check_mods(&root, &game_dir, &state);
    assert_eq!(again.checked, 1);
    forget_verdicts(&state);
    let game_dir = game(&dir, &[shared(&[0, 1, 44, 45])]);

    check_mods(&root, &game_dir, &state);
    assert_eq!(backup_of(&state), original);
    let _ = std::fs::remove_dir_all(&dir); // ignore-ok: cleanup
}

#[test]
fn test_a_repaired_mod_folder_keeps_the_original_wad_through_a_second_repair() {
    let dir = temp("folder_twice");
    let game_dir = game(&dir, &[shared(&[0, 1, 44])]);
    let root = dir.join("custom_mods");
    let mod_dir = root.join("skins").join("ZedFolder");
    std::fs::create_dir_all(mod_dir.join("META")).expect("meta");
    std::fs::write(mod_dir.join("META").join("info.json"), br#"{"Name":"Zed"}"#).expect("info");
    let wad = mod_dir.join("WAD").join("Zed.wad.client");
    std::fs::create_dir_all(wad.parent().expect("parent")).expect("dir");
    let original = wad_bytes(&[(skin0(), serialize_prop_links(&[shared(&[0, 1])], 3))]);
    std::fs::write(&wad, &original).expect("wad");
    let state = dir.join("state");
    check_mods(&root, &game_dir, &state);

    let game_dir = game(&dir, &[shared(&[0, 1, 44, 45])]);
    assert_eq!(check_mods(&root, &game_dir, &state).repaired.len(), 1);
    assert_eq!(
        restore_originals(std::slice::from_ref(&root), &state).restored,
        1
    );
    assert_eq!(std::fs::read(&wad).expect("read"), original);
    let _ = std::fs::remove_dir_all(&dir); // ignore-ok: cleanup
}
