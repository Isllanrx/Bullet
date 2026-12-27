use std::path::PathBuf;

use bullet_wad::hash::wad_path_hash;
use bullet_wad::prop::{PropFile, serialize_prop_file};
use bullet_wad::writer::{WadWriter, optimal_raw};

use super::*;

fn game_with_zed(name: &str, bin_version: u32) -> PathBuf {
    let game =
        std::env::temp_dir().join(format!("bullet-patch-check-{name}-{}", std::process::id()));
    let dir = game.join("DATA").join("FINAL").join("Champions");
    std::fs::create_dir_all(&dir).expect("dir");
    let bin = serialize_prop_file(&PropFile {
        version: bin_version,
        links: Vec::new(),
        entries: Vec::new(),
    })
    .expect("bin");
    let mut writer = WadWriter::default();
    writer.insert(
        wad_path_hash("data/characters/zed/skins/skin0.bin"),
        optimal_raw(bin).expect("entry"),
    );
    writer
        .write_to_file(&dir.join("Zed.wad.client"), &|| false)
        .expect("wad");
    game
}

#[test]
fn a_newer_bin_version_fails_and_names_both_versions() {
    let game = game_with_zed("known", 3);
    assert!(checks::bin_version(&checks::champions(&game)).is_ok());
    let newer = game_with_zed("newer", 4);
    let reason = checks::bin_version(&checks::champions(&newer)).expect_err("version 4");
    assert!(
        reason.contains("found version 4, Bullet knows 3"),
        "{reason}"
    );
    let _ = std::fs::remove_dir_all(&game); // ignore-ok: cleanup
    let _ = std::fs::remove_dir_all(&newer); // ignore-ok: cleanup
}

#[test]
fn tabled_names_the_game_no_longer_has_are_listed() {
    let game = game_with_zed("names", 3);
    let champions = checks::champions(&game);
    assert!(checks::names(&champions, &[("Zed", 0)], &[]).is_ok());
    let reason = checks::names(
        &champions,
        &[("Zed", 7), ("Gone", 0)],
        &[("Zed", "zedshadow")],
    )
    .expect_err("missing");
    for gone in ["skin Zed 7", "champion Gone", "record zedshadow of Zed"] {
        assert!(reason.contains(gone), "{reason}");
    }
    let _ = std::fs::remove_dir_all(&game); // ignore-ok: cleanup
}

#[test]
fn older_banks_the_game_still_ships_pass_and_a_newer_one_fails() {
    use checks::{Older, only_known};
    let found = |versions: &[u32]| {
        versions
            .iter()
            .map(|version| (*version, vec![format!("bank{version}")]))
            .collect()
    };
    let shipped = only_known(145, Older::StillRead, &found(&[134, 145]), &[]).expect("shipped");
    assert!(shipped.contains("1 older"), "{shipped}");
    let newer = only_known(145, Older::StillRead, &found(&[145, 150]), &[]).expect_err("newer");
    assert!(
        newer.contains("found version 150, Bullet knows 145"),
        "{newer}"
    );
}

#[test]
fn a_game_where_nothing_can_be_read_is_not_a_pass() {
    assert!(checks::bin_version(&[]).is_err());
    assert!(checks::bank_version(&[]).is_err());
}

#[test]
fn a_failed_probe_is_summed_up_by_its_first_failure() {
    let text = "root: x | WADs: 2\n  nao abriu a.wad.client: unsupported version 4.0\n";
    assert_eq!(
        headline(text, "WADs:", false),
        "nao abriu a.wad.client: unsupported version 4.0"
    );
    assert_eq!(headline(text, "WADs:", true), "root: x | WADs: 2");
}
