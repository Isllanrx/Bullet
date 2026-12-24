use super::super::tests::{temp, write_wad};
use super::*;

#[test]
fn every_wad_the_builder_merges_is_listed_and_its_links_are_checked() {
    let dir = temp("walker");
    let wad = dir.join("mod").join("Wad");
    let gone = bullet_wad::prop::serialize_prop_links(&["DATA/Gone.bin".to_owned()], 3);
    write_wad(&wad.join("Zed.wad.client"), &[(1, gone.clone())]);
    write_wad(&wad.join("Champions/Ahri.wad.client"), &[(2, gone.clone())]);
    write_wad(&wad.join("Jax.wad"), &[(3, gone.clone())]);
    std::fs::write(wad.join("readme.txt"), b"notes").expect("note");
    let raw = dir.join("mod").join("Raw");
    std::fs::create_dir_all(raw.join("data")).expect("raw");
    std::fs::write(raw.join("data/own.bin"), &gone).expect("bin");

    let found = mod_files(&dir.join("mod"));
    let mounts: Vec<String> = found.wads.iter().map(|wad| mod_mount(wad)).collect();
    assert_eq!(mounts, vec!["ahri", "jax", "zed", "_raw"]);
    assert_eq!(found.ignored, vec![wad.join("readme.txt")]);
    assert!(found.unreadable.is_empty());
    assert_eq!(mod_wads(&dir.join("mod")), found.wads);
    for wad in &found.wads {
        let compat = check(wad, &HashSet::new(), &mod_hashes(&found.wads)).expect("check");
        assert_eq!(compat.dangling, vec!["DATA/Gone.bin"], "{}", wad.display());
    }
    let _ = std::fs::remove_dir_all(&dir); // ignore-ok: cleanup
}
