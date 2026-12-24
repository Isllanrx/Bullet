use super::*;
use crate::build::wadalign::patch::SlotPatch;
use std::collections::HashMap;

struct Fixture(PathBuf);

impl Fixture {
    fn new(tag: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "bullet-kept-{tag}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let fixture = Self(root);
        std::fs::create_dir_all(fixture.game().join("DATA").join("FINAL")).unwrap();
        std::fs::create_dir_all(fixture.mods().join("skin").join("WAD")).unwrap();
        std::fs::write(fixture.wad("Zed.wad.client"), b"game bytes").unwrap();
        std::fs::write(fixture.mod_file(), b"mod bytes").unwrap();
        fixture
    }

    fn game(&self) -> PathBuf {
        self.0.join("Game")
    }

    fn mods(&self) -> PathBuf {
        self.0.join("mods")
    }

    fn plans(&self) -> PathBuf {
        self.0.join("plans")
    }

    fn wad(&self, name: &str) -> PathBuf {
        self.game().join("DATA").join("FINAL").join(name)
    }

    fn mod_file(&self) -> PathBuf {
        self.mods().join("skin").join("WAD").join("Zed.wad.client")
    }

    fn key(&self) -> PlanKey {
        self.key_on((11, false)).expect("key")
    }

    fn key_on(&self, map: key::MapRules) -> Option<PlanKey> {
        key::key_for(
            &self.game(),
            &self.mods(),
            &["skin".to_owned()],
            map,
            &|| false,
        )
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0); // ignore-ok: test fixture cleanup
    }
}

fn slot(offset: u64, fill: u8, len: usize) -> SlotPatch {
    let lead = (offset % 4096) as usize;
    let tail = ((4096 - (offset + len as u64) % 4096) % 4096) as usize;
    SlotPatch {
        data_offset: offset,
        checksum: u64::from(fill) << 8,
        chunk: vec![fill; len],
        original: vec![fill ^ 0xff; len],
        lead: vec![0x11; lead],
        tail: vec![0x22; tail],
    }
}

fn patch_for(fixture: &Fixture) -> WadAlignPatch {
    let mut wads = HashMap::new();
    wads.insert(
        fixture.wad("Zed.wad.client"),
        vec![slot(300, 7, 5000), slot(20_000, 9, 12)],
    );
    wads.insert(fixture.wad("Map11.wad.client"), vec![slot(8192, 3, 4096)]);
    WadAlignPatch { key: 0xfeed, wads }
}

fn same(left: &WadAlignPatch, right: &WadAlignPatch) -> bool {
    left.key == right.key
        && left.wads.len() == right.wads.len()
        && left.wads.iter().all(|(wad, slots)| {
            right.wads.get(wad).is_some_and(|other| {
                slots.len() == other.len()
                    && slots.iter().zip(other).all(|(a, b)| {
                        a.data_offset == b.data_offset
                            && a.checksum == b.checksum
                            && a.chunk == b.chunk
                            && a.original == b.original
                            && a.lead == b.lead
                            && a.tail == b.tail
                    })
            })
        })
}

fn only_plan(dir: &Path) -> PathBuf {
    let mut plans: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|e| e == EXTENSION))
        .collect();
    assert_eq!(plans.len(), 1, "{plans:?}");
    plans.remove(0)
}

#[test]
fn a_kept_plan_reads_back_exactly_as_it_was_planned() {
    let fixture = Fixture::new("roundtrip");
    let (key, patch) = (fixture.key(), patch_for(&fixture));
    let kept = store(&fixture.plans(), key, &patch);
    assert!(matches!(kept, Kept::Written(bytes) if bytes > patch.byte_count()));
    let read = load(&fixture.plans(), key, &fixture.game()).expect("kept plan");
    assert!(same(&patch, &read));
    assert_eq!(store(&fixture.plans(), key, &patch), Kept::Present);
}

#[test]
fn the_key_follows_the_mod_files_and_the_game_files() {
    let fixture = Fixture::new("key");
    let first = fixture.key();
    assert_eq!(first, fixture.key());
    std::fs::write(fixture.mod_file(), b"other mod bytes").unwrap();
    let changed_mod = fixture.key();
    assert_ne!(first.hash, changed_mod.hash);
    std::fs::write(fixture.wad("Zed.wad.client"), b"patched game bytes").unwrap();
    assert_ne!(changed_mod.hash, fixture.key().hash);
    let before = fixture.key();
    let later = SystemTime::now() + std::time::Duration::from_secs(90);
    std::fs::write(fixture.mod_file(), b"other mod bytes").unwrap();
    std::fs::File::options()
        .write(true)
        .open(fixture.mod_file())
        .and_then(|file| file.set_modified(later))
        .unwrap();
    assert_eq!(before, fixture.key(), "the same bytes written again");
    let missing = plan_key(
        &fixture.game(),
        &fixture.mods(),
        &["absent".to_owned()],
        &|| false,
    );
    assert!(missing.is_none());
    let no_game = plan_key(
        &fixture.mods(),
        &fixture.mods(),
        &["skin".to_owned()],
        &|| false,
    );
    assert!(no_game.is_none());
}

#[test]
fn a_stopped_key_reads_no_mod_file_and_leaves_no_key() {
    let fixture = Fixture::new("stopped");
    let mods = ["skin".to_owned()];
    let stopped = plan_key(&fixture.game(), &fixture.mods(), &mods, &|| true);
    assert!(stopped.is_none());
    fixture.key();
    let remembered = plan_key(&fixture.game(), &fixture.mods(), &mods, &|| true);
    assert!(
        remembered.is_some(),
        "digests already known need no reading"
    );
}

#[cfg(windows)]
#[test]
fn the_key_does_not_depend_on_how_the_game_folder_is_written() {
    let fixture = Fixture::new("spelling");
    let mods = ["skin".to_owned()];
    let key_in = |game: &Path| key::key_for(game, &fixture.mods(), &mods, (11, false), &|| false);
    let other = fixture.game().to_string_lossy().replace('\\', "/");
    assert_eq!(key_in(&fixture.game()), key_in(Path::new(&other)));
    let upper = other.replace("/Game", "/GAME");
    assert_eq!(key_in(&fixture.game()), key_in(Path::new(&upper)));
}

#[test]
fn the_key_follows_the_map_rules_the_planner_applies() {
    let fixture = Fixture::new("maprules");
    let rift = fixture.key_on((11, false)).expect("key");
    let aram = fixture.key_on((12, false)).expect("key");
    let no_unloaded = fixture.key_on((11, true)).expect("key");
    assert_ne!(rift.hash, aram.hash);
    assert_ne!(rift.hash, no_unloaded.hash);
    assert_ne!(aram.hash, no_unloaded.hash);
    assert_eq!(rift, fixture.key());
}

#[test]
fn a_plan_kept_for_other_mods_is_never_handed_out() {
    let fixture = Fixture::new("otherkey");
    let key = fixture.key();
    assert!(matches!(
        store(&fixture.plans(), key, &patch_for(&fixture)),
        Kept::Written(_)
    ));
    std::fs::write(fixture.mod_file(), b"a different mod").unwrap();
    let other = fixture.key();
    assert!(load(&fixture.plans(), other, &fixture.game()).is_none());
    let kept = only_plan(&fixture.plans());
    std::fs::rename(&kept, file_of(&fixture.plans(), other)).unwrap();
    assert!(load(&fixture.plans(), other, &fixture.game()).is_none());
    assert!(!file_of(&fixture.plans(), other).exists());
}

#[test]
fn a_damaged_or_cut_plan_is_removed_instead_of_used() {
    let fixture = Fixture::new("damaged");
    let (key, patch) = (fixture.key(), patch_for(&fixture));
    let path = file_of(&fixture.plans(), key);

    assert!(matches!(
        store(&fixture.plans(), key, &patch),
        Kept::Written(_)
    ));
    let mut bytes = std::fs::read(&path).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle] ^= 0x40;
    std::fs::write(&path, &bytes).unwrap();
    assert!(load(&fixture.plans(), key, &fixture.game()).is_none());
    assert!(!path.exists());

    assert!(matches!(
        store(&fixture.plans(), key, &patch),
        Kept::Written(_)
    ));
    let bytes = std::fs::read(&path).unwrap();
    for cut in [0, 7, 35, 36, 60, bytes.len() / 3, bytes.len() - 1] {
        std::fs::write(&path, &bytes[..cut]).unwrap();
        assert!(
            load(&fixture.plans(), key, &fixture.game()).is_none(),
            "cut at {cut}"
        );
        assert!(!path.exists());
    }
}

#[test]
fn a_plan_that_names_a_file_outside_the_game_folder_is_refused() {
    let fixture = Fixture::new("outside");
    let key = fixture.key();
    for stray in [
        fixture
            .mods()
            .join("skin")
            .join("WAD")
            .join("Zed.wad.client"),
        fixture.game().join("..").join("Elsewhere.wad.client"),
        fixture.game().join("League of Legends.exe"),
    ] {
        let mut wads = HashMap::new();
        wads.insert(stray.clone(), vec![slot(0, 1, 16)]);
        let patch = WadAlignPatch { key: 1, wads };
        assert!(matches!(
            store(&fixture.plans(), key, &patch),
            Kept::Written(_)
        ));
        assert!(
            load(&fixture.plans(), key, &fixture.game()).is_none(),
            "{}",
            stray.display()
        );
    }
}

#[test]
fn slots_out_of_order_or_with_frames_past_a_page_are_refused() {
    let fixture = Fixture::new("slots");
    let key = fixture.key();
    let wad = fixture.wad("Zed.wad.client");
    let mut long_lead = slot(4096 + 10, 1, 16);
    long_lead.lead = vec![0; 11];
    let mut long_tail = slot(4096, 1, 4000);
    long_tail.tail = vec![0; 97];
    for slots in [
        vec![slot(8192, 1, 16), slot(4096, 2, 16)],
        vec![slot(4096, 1, 64), slot(4100, 2, 16)],
        vec![long_lead],
        vec![long_tail],
    ] {
        let mut wads = HashMap::new();
        wads.insert(wad.clone(), slots);
        let patch = WadAlignPatch { key: 1, wads };
        assert!(matches!(
            store(&fixture.plans(), key, &patch),
            Kept::Written(_)
        ));
        assert!(load(&fixture.plans(), key, &fixture.game()).is_none());
    }
}

#[test]
fn an_empty_plan_is_not_kept() {
    let fixture = Fixture::new("empty");
    let kept = store(&fixture.plans(), fixture.key(), &WadAlignPatch::default());
    assert_eq!(kept, Kept::Skipped("empty"));
    assert!(!fixture.plans().exists());
}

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

    assert!(make_room(&dir, 300, 1000, None));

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

    assert!(make_room(&dir, 300, 5000, Some(FREE_MARGIN_BYTES)));
    assert!(!other_build.exists());
    assert!(oldest.exists(), "the dead plan freed enough");

    assert!(make_room(&dir, 300, 5000, Some(FREE_MARGIN_BYTES)));
    assert!(!oldest.exists());
    assert!(newest.exists());

    assert!(!make_room(&dir, 900, 5000, Some(FREE_MARGIN_BYTES)));
}

#[test]
fn reading_a_plan_marks_it_as_just_used() {
    let fixture = Fixture::new("touch");
    let (key, patch) = (fixture.key(), patch_for(&fixture));
    assert!(matches!(
        store(&fixture.plans(), key, &patch),
        Kept::Written(_)
    ));
    let path = file_of(&fixture.plans(), key);
    let old = SystemTime::now() - std::time::Duration::from_secs(3600);
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(old)
        .unwrap();
    assert!(load(&fixture.plans(), key, &fixture.game()).is_some());
    let used = std::fs::metadata(&path).unwrap().modified().unwrap();
    assert!(used > old + std::time::Duration::from_secs(1800));
}
