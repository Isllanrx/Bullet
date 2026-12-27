use super::tests::Fixture;
use super::*;

fn plan_file(dir: &Path, name: &str, len: usize, age_secs: u64) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, vec![0u8; len]).unwrap();
    let used = SystemTime::now() - std::time::Duration::from_secs(age_secs);
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(used)
        .unwrap();
    path
}

#[test]
fn the_least_recently_used_plans_leave_first_when_the_folder_is_full() {
    let fixture = Fixture::new("room");
    let dir = fixture.plans();
    std::fs::create_dir_all(&dir).unwrap();
    let epoch = key::epoch();
    let oldest = plan_file(&dir, &format!("{epoch:08x}-a.plan"), 400, 300);
    let middle = plan_file(&dir, &format!("{epoch:08x}-b.plan"), 400, 200);
    let newest = plan_file(&dir, &format!("{epoch:08x}-c.plan"), 400, 100);
    let other_build = plan_file(&dir, "00000000-d.plan", 10, 1);
    let leftover = plan_file(&dir, &format!("{epoch:08x}-e.partial"), 10, 1);
    let foreign = plan_file(&dir, "notes.txt", 10, 1);

    assert!(make_room(&dir, 300, 1000, None, None));

    assert!(!oldest.exists());
    assert!(!middle.exists());
    assert!(newest.exists());
    assert!(!other_build.exists());
    assert!(!leftover.exists());
    assert!(foreign.exists());
}

#[test]
fn a_nearly_full_drive_gives_up_dead_plans_then_old_ones_before_a_plan_is_refused() {
    let fixture = Fixture::new("free");
    let dir = fixture.plans();
    std::fs::create_dir_all(&dir).unwrap();
    let epoch = key::epoch();
    let other_build = plan_file(&dir, "00000000-d.plan", 400, 1);
    let oldest = plan_file(&dir, &format!("{epoch:08x}-a.plan"), 400, 300);
    let newest = plan_file(&dir, &format!("{epoch:08x}-b.plan"), 400, 100);

    assert!(make_room(&dir, 300, 5000, Some(FREE_MARGIN_BYTES), None));
    assert!(!other_build.exists());
    assert!(oldest.exists(), "the dead plan freed enough");

    assert!(make_room(&dir, 300, 5000, Some(FREE_MARGIN_BYTES), None));
    assert!(!oldest.exists());
    assert!(newest.exists());

    assert!(!make_room(&dir, 900, 5000, Some(FREE_MARGIN_BYTES), None));
}

#[cfg(windows)]
#[test]
fn plans_that_cannot_be_removed_still_count_toward_the_limit() {
    use std::os::windows::fs::OpenOptionsExt;
    let fixture = Fixture::new("held");
    let dir = fixture.plans();
    std::fs::create_dir_all(&dir).unwrap();
    let held = |path: &Path| {
        std::fs::File::options()
            .read(true)
            .share_mode(0)
            .open(path)
            .unwrap()
    };
    let other_build = plan_file(&dir, "00000000-d.plan", 800, 1);
    let open = held(&other_build);
    assert!(!make_room(&dir, 300, 1000, None, None));
    drop(open);
    let current = plan_file(&dir, &format!("{:08x}-a.plan", key::epoch()), 800, 1);
    let open = held(&current);
    assert!(!make_room(&dir, 300, 1000, None, None));
    drop(open);
    assert!(make_room(&dir, 300, 1000, None, None));
}

#[test]
fn a_plan_larger_than_the_limit_never_fits() {
    let fixture = Fixture::new("larger");
    assert!(!make_room(&fixture.plans(), 1001, 1000, None, None));
}

#[test]
fn plans_are_not_removed_when_removing_all_of_them_would_not_make_room() {
    let fixture = Fixture::new("short");
    let dir = fixture.plans();
    std::fs::create_dir_all(&dir).unwrap();
    let epoch = key::epoch();
    let first = plan_file(&dir, &format!("{epoch:08x}-a.plan"), 400, 300);
    let second = plan_file(&dir, &format!("{epoch:08x}-b.plan"), 400, 100);

    let free = FREE_MARGIN_BYTES - 1000;
    assert!(!make_room(&dir, 300, 5000, Some(free), None));

    assert!(first.exists() && second.exists());
    assert!(make_room(&dir, 300, 5000, Some(free + 500), None));
    assert!(!first.exists() && !second.exists());
}

#[test]
fn a_spare_plan_only_takes_the_place_of_other_spare_plans() {
    let fixture = Fixture::new("spare");
    let dir = fixture.plans();
    std::fs::create_dir_all(&dir).unwrap();
    let epoch = key::epoch();
    let selected = plan_file(&dir, &format!("{epoch:08x}-a.plan"), 400, 300);
    let age = SPARE_AGE.as_secs();
    let spare = plan_file(&dir, &format!("{epoch:08x}-b.plan"), 400, age);
    let before = Some(SystemTime::now() - SPARE_AGE / 2);

    assert!(!make_room(&dir, 700, 1000, None, before));
    assert!(selected.exists() && spare.exists());

    assert!(make_room(&dir, 500, 1000, None, before));
    assert!(selected.exists());
    assert!(!spare.exists());

    let spare = plan_file(&dir, &format!("{epoch:08x}-c.plan"), 400, age);
    assert!(make_room(&dir, 300, 1000, None, None));
    assert!(
        selected.exists(),
        "a selected plan outlives a newer spare one"
    );
    assert!(!spare.exists());
}
