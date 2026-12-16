use super::warm::{WarmOutcome, patched_under, plan_gate, warm_blocking};
use crate::build::wadalign;
use crate::error::InjectError;
use bullet_wad::writer::Payload;
use bullet_wad::{WadWriter, WriterEntry};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

const HASH: u64 = 0x5EED_0000_0000_0042;

struct Fixture(PathBuf);

impl Fixture {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "bullet_warm_{name}_{}_{}",
            std::process::id(),
            seed()
        ));
        let _ = std::fs::remove_dir_all(&root); // ignore-ok: fixture may not exist yet
        std::fs::create_dir_all(&root).expect("root");
        Self(root)
    }

    fn game(&self) -> PathBuf {
        self.0.join("Game")
    }

    fn mods(&self) -> PathBuf {
        self.0.join("mods")
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0); // ignore-ok: fixture cleanup
    }
}

fn seed() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

fn noise(len: usize, salt: u128) -> Vec<u8> {
    let mut state = (salt as u64) ^ 0x9E37_79B9_7F4A_7C15;
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 24) as u8
        })
        .collect()
}

fn wad(path: &Path, kind: u8, stored: Vec<u8>, usz: usize) {
    wad_many(path, kind, vec![(HASH, stored, usz)]);
}

fn wad_many(path: &Path, kind: u8, entries: Vec<(u64, Vec<u8>, usize)>) {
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

fn skin_setup(fixture: &Fixture) {
    let salt = seed();
    let original = noise(6000, salt);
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
    let mut replacement = noise(64, salt.wrapping_add(1));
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
    let patch = wadalign::build_patch(&game, &entries, &cancel).expect("patch");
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
    let salt = seed();
    let game = fixture.game();
    let mut originals = Vec::new();
    let mut replacements = Vec::new();
    for index in 0..count {
        let hash = HASH.wrapping_add(index);
        let original = noise(6000, salt.wrapping_add(u128::from(index) * 2));
        let frame = zstd::bulk::compress(&original, 3).expect("compress");
        originals.push((hash, frame, original.len()));
        let mut replacement = noise(64, salt.wrapping_add(u128::from(index) * 2 + 1));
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
