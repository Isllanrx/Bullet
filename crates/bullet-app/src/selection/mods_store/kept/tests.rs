use super::super::stage::{make_room, stage_one};
use super::super::*;
use super::*;

struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("bullet_mods_kept_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path); // ignore-ok: fixture may not exist yet
        std::fs::create_dir_all(&path).expect("temp dir");
        Self(path)
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0); // ignore-ok: fixture cleanup
    }
}

fn ages(seconds: &[(&str, u64)]) -> Vec<(String, Duration)> {
    seconds
        .iter()
        .map(|(name, age)| ((*name).to_owned(), Duration::from_secs(*age)))
        .collect()
}

#[test]
fn an_extraction_used_a_moment_ago_stays_even_without_room_on_disk() {
    let kept = select(
        &ages(&[("cm_b", 5), ("cm_a", 119), ("cm_old", 121)]),
        &["cm_now".into()],
        false,
    );
    assert_eq!(kept, ["cm_now", "cm_b", "cm_a"]);
}

#[test]
fn with_room_on_disk_the_three_latest_older_extractions_stay_for_ten_minutes() {
    let kept = select(
        &ages(&[
            ("cm_1", 130),
            ("cm_2", 200),
            ("cm_now", 250),
            ("cm_3", 300),
            ("cm_4", 400),
        ]),
        &["cm_now".into()],
        true,
    );
    assert_eq!(kept, ["cm_now", "cm_1", "cm_2", "cm_3"]);
    assert!(select(&ages(&[("cm_x", 601)]), &[], true).is_empty());
}

#[test]
fn a_mod_taken_off_and_put_back_is_not_unpacked_again() {
    let root = TempDir::new("root");
    let staging = TempDir::new("staging");
    std::fs::create_dir_all(root.0.join("ui")).expect("ui");
    let mut writer = zip::ZipWriter::new(
        std::fs::File::create(root.0.join("ui").join("Clean HUD.fantome")).expect("archive"),
    );
    let options: zip::write::FileOptions<'_, '_, ()> = zip::write::FileOptions::default();
    for (name, body) in [("META/info.json", &b"{}"[..]), ("WAD/UI.wad.client", b"x")] {
        writer.start_file(name, options).expect("entry");
        std::io::Write::write_all(&mut writer, body).expect("body");
    }
    writer.finish().expect("finish");
    let roots = [ModRoot {
        path: root.0.clone(),
        source: ModSource::Bullet,
    }];
    let catalog = scan_catalog(&roots, Some(238), &|_| false);
    let selection = ModSelection {
        others: vec!["bullet:ui/Clean HUD".into()],
        ..Default::default()
    };

    let staged = stage_selected(&catalog, &selection, Some(238), &staging.0);
    assert_eq!(staged.len(), 1);
    let marker = staging.0.join(&staged[0]).join("marker");
    std::fs::write(&marker, b"first extraction").expect("marker");

    let none = stage_selected(&catalog, &ModSelection::default(), Some(238), &staging.0);
    assert!(none.is_empty());
    assert!(
        marker.is_file(),
        "taking the mod off does not delete what was unpacked a moment ago"
    );

    let again = stage_selected(&catalog, &selection, Some(238), &staging.0);
    assert_eq!(again, staged);
    assert!(
        marker.is_file(),
        "putting it back reuses the folder instead of unpacking the archive again"
    );
}

#[test]
fn a_full_disk_frees_old_extractions_first_and_recent_ones_only_if_still_short() {
    let staging = TempDir::new("room");
    let old = staging.0.join("cm_old");
    let recent = staging.0.join("cm_recent");
    let this_arm = staging.0.join("cm_this_arm");
    for dir in [&old, &recent, &this_arm] {
        std::fs::create_dir_all(dir).expect("dir");
    }
    note_used(&recent);
    let in_use = ["cm_this_arm".to_owned()];
    let room = |blocker: &Path| {
        let blocker = blocker.to_path_buf();
        move || Ok::<u64, String>(if blocker.exists() { 10 } else { 100 })
    };

    let arm = Staging::ForTheArm;
    assert_eq!(
        make_room(&staging.0, &in_use, arm, 50, &|| Ok::<u64, String>(100)),
        Ok(100)
    );
    assert!(old.exists(), "nothing is removed while there is room");

    assert_eq!(
        make_room(&staging.0, &in_use, arm, 50, &room(&old)),
        Ok(100)
    );
    assert!(!old.exists() && recent.exists() && this_arm.exists());

    assert_eq!(
        make_room(&staging.0, &in_use, arm, 50, &room(&recent)),
        Ok(100)
    );
    assert!(!recent.exists() && this_arm.exists());

    assert_eq!(
        make_room(&staging.0, &in_use, arm, 50, &|| Ok::<u64, String>(10)),
        Ok(10)
    );
    assert!(
        this_arm.exists(),
        "what this arm already prepared is never removed"
    );
}

#[test]
fn work_done_ahead_never_removes_a_recent_extraction_even_when_space_stays_short() {
    let staging = TempDir::new("room_ahead");
    let old = staging.0.join("cm_old");
    let recent = staging.0.join("cm_recent");
    for dir in [&old, &recent] {
        std::fs::create_dir_all(dir).expect("dir");
    }
    note_used(&recent);
    let free = make_room(&staging.0, &[], Staging::InBackground, 50, &|| {
        Ok::<u64, String>(10)
    });
    assert_eq!(free, Ok(10));
    assert!(!old.exists(), "an old extraction still makes room");
    assert!(recent.exists(), "a running arm may be reading this one");
}

#[test]
fn a_folder_mod_is_copied_again_only_after_its_files_change() {
    let root = TempDir::new("folder_root");
    let staging = TempDir::new("folder_staging");
    let source = root.0.join("ui").join("Flat HUD");
    std::fs::create_dir_all(source.join("META")).expect("meta");
    std::fs::create_dir_all(source.join("WAD")).expect("wad");
    std::fs::write(source.join("META").join("info.json"), b"{}").expect("info");
    std::fs::write(source.join("WAD").join("UI.wad.client"), b"x").expect("wad file");
    let roots = [ModRoot {
        path: root.0.clone(),
        source: ModSource::Bullet,
    }];
    let catalog = scan_catalog(&roots, Some(238), &|_| false);
    let selection = ModSelection {
        others: vec!["bullet:ui/Flat HUD".into()],
        ..Default::default()
    };

    let staged = stage_selected(&catalog, &selection, Some(238), &staging.0);
    assert_eq!(staged.len(), 1);
    let marker = staging.0.join(&staged[0]).join("marker");
    std::fs::write(&marker, b"being read by a plan").expect("marker");
    let again = stage_selected(&catalog, &selection, Some(238), &staging.0);
    assert_eq!(again, staged);
    assert!(marker.is_file(), "an unchanged folder is not rebuilt");

    std::fs::write(source.join("WAD").join("UI.wad.client"), b"changed").expect("edit");
    let changed = stage_selected(&catalog, &selection, Some(238), &staging.0);
    assert_ne!(changed, staged);
    let copy = staging
        .0
        .join(&changed[0])
        .join("WAD")
        .join("UI.wad.client");
    assert_eq!(std::fs::read(copy).expect("copy"), b"changed");
}

#[test]
fn a_stopped_extraction_leaves_nothing_behind() {
    let root = TempDir::new("stopped_root");
    let staging = TempDir::new("stopped_staging");
    std::fs::create_dir_all(root.0.join("ui")).expect("ui");
    let mut writer = zip::ZipWriter::new(
        std::fs::File::create(root.0.join("ui").join("Big HUD.fantome")).expect("archive"),
    );
    let options: zip::write::FileOptions<'_, '_, ()> = zip::write::FileOptions::default();
    for (name, body) in [("META/info.json", &b"{}"[..]), ("WAD/UI.wad.client", b"x")] {
        writer.start_file(name, options).expect("entry");
        std::io::Write::write_all(&mut writer, body).expect("body");
    }
    writer.finish().expect("finish");
    let roots = [ModRoot {
        path: root.0.clone(),
        source: ModSource::Bullet,
    }];
    let catalog = scan_catalog(&roots, Some(238), &|_| false);
    let entry = catalog.find("bullet:ui/Big HUD").expect("entry");

    let stop = std::sync::atomic::AtomicBool::new(true);
    let refused = stage_one(entry, &staging.0, &[], Staging::InBackground, &stop);
    assert!(refused.is_err(), "{refused:?}");
    let left = std::fs::read_dir(&staging.0).expect("staging").count();
    assert_eq!(left, 0, "no half extraction stays on disk");

    let go = std::sync::atomic::AtomicBool::new(false);
    let staged = stage_one(entry, &staging.0, &[], Staging::ForTheArm, &go).expect("staged");
    assert!(is_valid_mod_dir(&staging.0.join(staged)));
}
