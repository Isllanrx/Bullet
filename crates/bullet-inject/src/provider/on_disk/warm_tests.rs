use super::plan::plan_or_load;
use super::warm::{WarmOutcome, patched_under, plan_ahead, plan_gate, warm_blocking};
use crate::build::wadalign;
use crate::error::InjectError;
use bullet_wad::writer::Payload;
use bullet_wad::{WadWriter, WriterEntry};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

const HASH: u64 = 0x5EED_0000_0000_0042;

pub(super) struct Fixture(pub(super) PathBuf);

impl Fixture {
    pub(super) fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "bullet_warm_{name}_{}_{}",
            std::process::id(),
            seed()
        ));
        let _ = std::fs::remove_dir_all(&root); // ignore-ok: fixture may not exist yet
        std::fs::create_dir_all(&root).expect("root");
        Self(root)
    }

    pub(super) fn game(&self) -> PathBuf {
        self.0.join("Game")
    }

    pub(super) fn mods(&self) -> PathBuf {
        self.0.join("mods")
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0); // ignore-ok: fixture cleanup
    }
}

pub(super) fn seed() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

pub(super) fn noise(len: usize, stream: u128) -> Vec<u8> {
    let mut state = (stream as u64) ^ 0x9E37_79B9_7F4A_7C15;
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 24) as u8
        })
        .collect()
}

pub(super) fn wad(path: &Path, kind: u8, stored: Vec<u8>, usz: usize) {
    wad_many(path, kind, vec![(HASH, stored, usz)]);
}

pub(super) fn wad_many(path: &Path, kind: u8, entries: Vec<(u64, Vec<u8>, usize)>) {
    let mut writer = WadWriter::default();
    for (hash, stored, usz) in entries {
        writer.insert(
            hash,
            WriterEntry {
                kind,
                subchunk_count: 0,
                first_subchunk: 0,
                uncompressed_size: usz as u64,
                checksum: bullet_wad::hash::content_checksum(&stored),
                payload: Payload::Memory(Arc::from(stored)),
            },
        );
    }
    std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
    std::fs::write(path, writer.to_bytes().expect("wad")).expect("write");
}

pub(super) fn skin_setup(fixture: &Fixture) {
    let stream = seed();
    let original = noise(6000, stream);
    let frame = zstd::bulk::compress(&original, 3).expect("compress");
    let game = fixture.game();
    wad(
        &game.join("DATA/FINAL/Champions/Zed.wad.client"),
        3,
        frame,
        original.len(),
    );
    std::fs::write(game.join("League of Legends.exe"), b"exe").expect("exe");
    let skin = fixture.mods().join("zed_skin");
    std::fs::create_dir_all(skin.join("META")).expect("meta");
    std::fs::write(skin.join("META/info.json"), "{}").expect("info");
    let mut replacement = noise(64, stream.wrapping_add(1));
    replacement.resize(1500, 0x5A);
    let usz = replacement.len();
    wad(&skin.join("WAD/Zed.wad.client"), 0, replacement, usz);
}

fn snapshot(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut files = BTreeMap::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(next) = pending.pop() {
        for item in std::fs::read_dir(&next).expect("read dir").flatten() {
            let path = item.path();
            if path.is_dir() {
                pending.push(path);
            } else {
                files.insert(path.clone(), std::fs::read(&path).expect("read file"));
            }
        }
    }
    files
}

#[test]
fn a_warm_leaves_the_game_folder_untouched_and_the_arm_plan_then_hits_its_fits() {
    let fixture = Fixture::new("hit");
    skin_setup(&fixture);
    let (game, mods) = (fixture.game(), fixture.mods());
    let before = snapshot(&game);
    let cancel = AtomicBool::new(false);

    let warmed = warm_blocking(&game, &mods, &["zed_skin".to_owned()], &cancel).expect("warm");

    let WarmOutcome::Done(report) = warmed else {
        panic!("a clean game folder is warmed, got {warmed:?}");
    };
    assert!(
        report.placed >= 1,
        "the skin entry reaches its slot: {report:?}"
    );
    assert!(
        report.misses >= 1,
        "a new payload is compressed once: {report:?}"
    );
    assert_eq!(
        snapshot(&game),
        before,
        "warm writes nothing to the game folder"
    );

    wadalign::stats::begin();
    let entries = super::collect_overlay_entries(&game, &mods, &["zed_skin".to_owned()], &cancel)
        .expect("entries");
    let (patch, _) =
        wadalign::build_patch(&game, &entries, &wadalign::SlotKeys::new(), &cancel).expect("patch");
    let arm = wadalign::stats::finish();
    assert!(patch.slot_count() >= 1);
    assert_eq!(
        arm.align.misses, 0,
        "the arm compresses nothing the warm already fitted"
    );
    assert!(arm.align.mem_hits + arm.align.disk_hits >= 1);
    assert_eq!(
        snapshot(&game),
        before,
        "planning alone never writes either"
    );
}

#[test]
fn a_cancelled_warm_stops_before_reading_the_game() {
    let fixture = Fixture::new("cancel");
    let cancel = AtomicBool::new(true);
    let result = warm_blocking(&fixture.game(), &fixture.mods(), &[], &cancel);
    assert!(matches!(result, Err(InjectError::Cancelled)), "{result:?}");
}

#[test]
fn a_warm_waits_while_a_real_plan_holds_the_gate() {
    let fixture = Fixture::new("gate");
    let held = plan_gate();
    let (game, mods) = (fixture.game(), fixture.mods());
    let waiter = std::thread::spawn(move || {
        let started = std::time::Instant::now();
        let result = warm_blocking(&game, &mods, &[], &AtomicBool::new(true));
        (started.elapsed(), result)
    });
    std::thread::sleep(std::time::Duration::from_millis(150));
    drop(held);
    let (waited, result) = waiter.join().expect("warm thread");
    assert!(
        waited >= std::time::Duration::from_millis(100),
        "{waited:?}"
    );
    assert!(matches!(result, Err(InjectError::Cancelled)));
}

#[test]
fn only_a_patch_left_inside_this_game_folder_blocks_a_warm() {
    let game = Path::new("C:/Riot Games/League of Legends/Game");
    let inside = game.join("DATA/FINAL/Champions/Zed.wad.client");
    let elsewhere = PathBuf::from("D:/Other/Game/DATA/FINAL/Global.wad.client");
    assert!(patched_under(&[elsewhere.clone(), inside], game));
    assert!(!patched_under(&[elsewhere], game));
    assert!(!patched_under(&[], game));
}

fn many_entries_setup(fixture: &Fixture, count: u64) {
    let stream = seed();
    let game = fixture.game();
    let mut originals = Vec::new();
    let mut replacements = Vec::new();
    for index in 0..count {
        let hash = HASH.wrapping_add(index);
        let original = noise(6000, stream.wrapping_add(u128::from(index) * 2));
        let frame = zstd::bulk::compress(&original, 3).expect("compress");
        originals.push((hash, frame, original.len()));
        let mut replacement = noise(64, stream.wrapping_add(u128::from(index) * 2 + 1));
        replacement.resize(1500, 0x5A);
        let usz = replacement.len();
        replacements.push((hash, replacement, usz));
    }
    wad_many(
        &game.join("DATA/FINAL/Champions/Zed.wad.client"),
        3,
        originals,
    );
    std::fs::write(game.join("League of Legends.exe"), b"exe").expect("exe");
    let skin = fixture.mods().join("zed_skin");
    std::fs::create_dir_all(skin.join("META")).expect("meta");
    std::fs::write(skin.join("META/info.json"), "{}").expect("info");
    wad_many(&skin.join("WAD/Zed.wad.client"), 0, replacements);
}

#[test]
fn a_real_plan_waits_for_a_cancelled_warm_only_a_bounded_time() {
    const ENTRIES: u64 = 2000;
    let full = Fixture::new("bounded_full");
    many_entries_setup(&full, ENTRIES);
    let started = std::time::Instant::now();
    let warmed = warm_blocking(
        &full.game(),
        &full.mods(),
        &["zed_skin".to_owned()],
        &AtomicBool::new(false),
    )
    .expect("full warm");
    let whole = started.elapsed();
    assert!(
        matches!(warmed, WarmOutcome::Done(r) if r.placed >= 1),
        "{warmed:?}"
    );

    let fixture = Fixture::new("bounded_cancel");
    many_entries_setup(&fixture, ENTRIES);
    let cancel = Arc::new(AtomicBool::new(false));
    let (game, mods) = (fixture.game(), fixture.mods());
    let warm_cancel = Arc::clone(&cancel);
    let warm = std::thread::spawn(move || {
        warm_blocking(&game, &mods, &["zed_skin".to_owned()], &warm_cancel)
    });
    std::thread::sleep(whole / 3);
    cancel.store(true, std::sync::atomic::Ordering::SeqCst);
    let cancelled_at = std::time::Instant::now();
    let gate = plan_gate();
    let waited = cancelled_at.elapsed();
    drop(gate);
    let result = warm.join().expect("warm thread");
    assert!(matches!(result, Err(InjectError::Cancelled)), "{result:?}");
    assert!(
        waited < whole / 4,
        "the real plan waited {waited:?} for a cancelled warm whose whole run takes {whole:?}"
    );
}

pub(super) fn same_slots(left: &wadalign::WadAlignPatch, right: &wadalign::WadAlignPatch) -> bool {
    left.key == right.key
        && left.wads.len() == right.wads.len()
        && left.wads.iter().all(|(wad, slots)| {
            right.wads.get(wad).is_some_and(|other| {
                slots.len() == other.len()
                    && slots.iter().zip(other).all(|(a, b)| {
                        (a.data_offset, a.checksum) == (b.data_offset, b.checksum)
                            && (&a.chunk, &a.original) == (&b.chunk, &b.original)
                            && (&a.lead, &a.tail) == (&b.lead, &b.tail)
                    })
            })
        })
}

pub(super) fn files_in(dir: &Path) -> usize {
    std::fs::read_dir(dir).map_or(0, |items| items.flatten().count())
}

#[test]
fn a_warm_keeps_its_plan_and_the_next_plan_is_read_instead_of_built() {
    let fixture = Fixture::new("kept");
    skin_setup(&fixture);
    let (game, mods, store) = (fixture.game(), fixture.mods(), fixture.0.join("plans"));
    let names = ["zed_skin".to_owned()];
    let cancel = AtomicBool::new(false);
    let before = snapshot(&game);

    let (warmed, wads) = plan_ahead(Some(&store), &game, &mods, &names, &cancel).expect("warm");
    assert!(
        matches!(warmed, WarmOutcome::Done(r) if r.kept && !r.reused && r.placed >= 1),
        "{warmed:?}"
    );
    assert_eq!((wads.len(), files_in(&store)), (1, 1));

    wadalign::stats::begin();
    let read = plan_or_load(Some(&store), &game, &mods, &names, &cancel).expect("read");
    let reading = wadalign::stats::finish().align;
    assert!(read.origin.is_kept(), "the kept plan is used");
    assert_eq!(
        reading.misses + reading.mem_hits + reading.disk_hits,
        0,
        "a kept plan fits nothing again"
    );
    let built = plan_or_load(None, &game, &mods, &names, &cancel).expect("built");
    assert!(!built.origin.is_kept());
    assert!(
        same_slots(&read.patch, &built.patch),
        "the kept plan is the plan a new run builds"
    );
    assert_eq!(snapshot(&game), before);

    let (again, _) = plan_ahead(Some(&store), &game, &mods, &names, &cancel).expect("again");
    assert!(
        matches!(again, WarmOutcome::Done(r) if r.kept && r.reused),
        "{again:?}"
    );

    std::fs::write(mods.join("zed_skin/META/info.json"), "{\"v\":2}").expect("mod change");
    let changed = plan_or_load(Some(&store), &game, &mods, &names, &cancel).expect("changed");
    assert!(!changed.origin.is_kept(), "a changed mod is planned again");
}

#[cfg(windows)]
#[test]
fn a_plan_built_while_a_game_archive_was_locked_is_used_but_not_kept() {
    use std::os::windows::fs::OpenOptionsExt;
    let fixture = Fixture::new("locked");
    skin_setup(&fixture);
    let (game, mods, store) = (fixture.game(), fixture.mods(), fixture.0.join("plans"));
    let names = ["zed_skin".to_owned()];
    let lender = game.join("DATA/FINAL/Global.wad.client");
    wad(&lender, 0, noise(64, 1), 64);
    let locked = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&lender)
        .expect("lock");
    let cancel = AtomicBool::new(false);
    let (warmed, _) = plan_ahead(Some(&store), &game, &mods, &names, &cancel).expect("warm");
    assert!(
        matches!(warmed, WarmOutcome::Done(r) if !r.kept && r.placed >= 1),
        "{warmed:?}"
    );
    drop(locked);
    let (warmed, _) = plan_ahead(Some(&store), &game, &mods, &names, &cancel).expect("warm");
    assert!(
        matches!(warmed, WarmOutcome::Done(r) if r.kept),
        "{warmed:?}"
    );
}

#[test]
fn an_arm_keeps_the_plan_it_built_and_drops_a_kept_plan_that_failed() {
    let fixture = Fixture::new("arm_kept");
    skin_setup(&fixture);
    let (game, mods) = (fixture.game(), fixture.mods());
    let names = ["zed_skin".to_owned()];
    let cancel = AtomicBool::new(false);
    wadalign::kept::keep_plans_in(&fixture.0.join("plans"));
    let store = wadalign::kept::plans_folder().expect("plans folder");

    let built = plan_or_load(Some(store), &game, &mods, &names, &cancel).expect("built");
    assert!(!built.origin.is_kept());
    built.origin.forget();
    built.origin.keep_later();
    assert_eq!(files_in(store), 1, "the arm keeps the plan it built");

    let read = plan_or_load(Some(store), &game, &mods, &names, &cancel).expect("read");
    assert!(read.origin.is_kept());
    read.origin.keep_later();
    assert_eq!(files_in(store), 1);
    read.origin.forget();
    assert_eq!(
        files_in(store),
        0,
        "a kept plan whose arm failed is dropped"
    );
}
