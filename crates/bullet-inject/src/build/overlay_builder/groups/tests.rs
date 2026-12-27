use super::super::tests::{TempDir, game, make_mod, write_wad};
use super::independent_groups;
use std::path::Path;

fn add(mods: &Path, name: &str, archive: &str, hash: u64) {
    let folder = make_mod(mods, name).join("WAD").join(archive);
    write_wad(&folder, &[(hash, name.as_bytes())]);
}

fn groups(root: &Path, mods: &[&str]) -> Vec<Vec<String>> {
    let names: Vec<String> = mods.iter().map(|name| (*name).to_owned()).collect();
    independent_groups(&root.join("Game"), &root.join("mods"), &names).expect("groups")
}

#[test]
fn mods_are_grouped_by_the_archives_and_paths_they_change() {
    let temp = TempDir::new("groups");
    let root = &temp.0;
    game(root);
    let mods = root.join("mods");
    add(&mods, "zed", "Zed.wad.client", 1);
    add(&mods, "map", "Map11.wad.client", 10);
    add(&mods, "shadow", "Shadow.wad.client", 9);
    add(&mods, "bridge", "Shadow.wad.client", 10);
    add(&mods, "unknown", "Renamed.wad.client", 77);
    assert_eq!(
        groups(root, &["zed", "map", "shadow"]),
        [["zed"], ["map"], ["shadow"]]
    );
    assert_eq!(
        groups(root, &["bridge", "zed", "map", "shadow"]),
        [vec!["bridge", "map", "shadow"], vec!["zed"]],
        "a mod that touches two groups joins them in the order of the list"
    );
    assert_eq!(groups(root, &["zed", "unknown", "map"]).len(), 1);
}

#[test]
fn loose_files_and_unreadable_mods_are_seen() {
    let temp = TempDir::new("groups_loose");
    let root = &temp.0;
    game(root);
    let mods = root.join("mods");
    add(&mods, "zed", "Zed.wad.client", 0x0a);
    let folder = make_mod(&mods, "loose").join("WAD/Shadow.wad.client");
    std::fs::create_dir_all(&folder).expect("folder");
    std::fs::write(folder.join("000000000000000a.bin"), b"same path").expect("file");
    assert_eq!(groups(root, &["zed", "loose"]).len(), 1);
    let broken = make_mod(&mods, "broken").join("WAD");
    std::fs::create_dir_all(&broken).expect("folder");
    std::fs::write(broken.join("Zed.wad.client"), b"no").expect("file");
    let names = ["zed".to_owned(), "broken".to_owned()];
    assert!(independent_groups(&root.join("Game"), &mods, &names).is_err());
}
