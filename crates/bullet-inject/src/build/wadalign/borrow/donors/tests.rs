use super::loot::{ALSO_USED_BY_GLOBAL, ALSO_USED_BY_UI, LISTED_BY};
use super::*;
use crate::build::wadalign::borrow::pool::CandidatePool;
use crate::build::wadalign::host_index::{HostIndex, HostSlot};
use bullet_wad::CompressionType;
use bullet_wad::align::SlotSpec;
use bullet_wad::hash::wad_path_hash;
use bullet_wad::prop::{PropEntry, PropFile, serialize_prop_file};
use bullet_wad::writer::{WadWriter, optimal_raw};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const COMPANION: &str = "ASSETS/Loot/Companions/one.png";
const PLAYBOOK: &str = "assets/ux/tft/mograph/playbooks/two.tex";
const USED_ELSEWHERE: &str = "assets/loot/companions/used.png";
const OTHER_FOLDER: &str = "assets/characters/petchibi/hud/icon.tex";
const NOT_IN_THE_GAME: &str = "assets/loot/companions/absent.png";

struct Game(PathBuf);

impl Drop for Game {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).expect("remove the test archives");
    }
}

fn game() -> Game {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "bullet-loot-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).expect("test folder");
    Game(dir)
}

fn write_wad(path: &Path, entries: &[(u64, Vec<u8>)]) {
    let mut writer = WadWriter::default();
    for (hash, bytes) in entries {
        writer.insert(*hash, optimal_raw(bytes.clone()).expect("raw"));
    }
    std::fs::write(path, writer.to_bytes().expect("wad")).expect("write");
}

fn naming(paths: &[&str]) -> Vec<u8> {
    serialize_prop_file(&PropFile {
        version: 3,
        links: Vec::new(),
        entries: vec![PropEntry {
            class_hash: 1,
            key_hash: 2,
            body: string_fields(paths),
        }],
    })
    .expect("BIN")
}

fn string_fields(paths: &[&str]) -> Vec<u8> {
    let mut body = u16::try_from(paths.len())
        .expect("count")
        .to_le_bytes()
        .to_vec();
    for (path, name) in paths.iter().zip(1u32..) {
        body.extend_from_slice(&name.to_le_bytes());
        body.push(16);
        body.extend_from_slice(&u16::try_from(path.len()).expect("len").to_le_bytes());
        body.extend_from_slice(path.as_bytes());
    }
    body
}

fn hosts_of(dir: &Path) -> HostIndex {
    HostIndex::from([
        (
            "global".to_owned(),
            vec![slot(dir, "Global.wad.client", COMPANION)],
        ),
        (
            "ui".to_owned(),
            vec![slot(dir, "UI.wad.client", OTHER_FOLDER)],
        ),
    ])
}

fn slot(dir: &Path, wad: &str, path: &str) -> HostSlot {
    HostSlot {
        wad_path: dir.join(wad),
        path_hash: wad_path_hash(path),
        data_offset: 0x1000,
        spec: SlotSpec {
            csz: 90_000,
            usz: 262_156,
            checksum: 7,
            kind: CompressionType::Zstd,
        },
        shared: false,
    }
}

#[test]
fn loot_images_named_only_by_the_loot_lists_lend_their_slots() {
    let game = game();
    write_wad(
        &game.0.join("Global.wad.client"),
        &[
            (
                LISTED_BY[0],
                naming(&[COMPANION, USED_ELSEWHERE, OTHER_FOLDER, NOT_IN_THE_GAME]),
            ),
            (LISTED_BY[1], naming(&[PLAYBOOK])),
            (LISTED_BY[2], b"not a BIN".to_vec()),
            (ALSO_USED_BY_GLOBAL[0], naming(&[USED_ELSEWHERE])),
            (ALSO_USED_BY_GLOBAL[1], naming(&[])),
            (wad_path_hash(COMPANION), vec![1; 40]),
            (wad_path_hash(PLAYBOOK), vec![2; 40]),
            (wad_path_hash(USED_ELSEWHERE), vec![3; 40]),
            (wad_path_hash(OTHER_FOLDER), vec![4; 40]),
        ],
    );
    write_wad(
        &game.0.join("UI.wad.client"),
        &[(ALSO_USED_BY_UI[0], naming(&[PLAYBOOK]))],
    );
    let hosts = hosts_of(&game.0);
    assert_eq!(
        *loot_donors(&hosts),
        HashMap::from([(wad_path_hash(COMPANION), COMPANION.to_owned())])
    );
}

#[test]
fn a_game_without_the_loot_lists_lends_only_the_fixed_donors() {
    let game = game();
    write_wad(
        &game.0.join("Global.wad.client"),
        &[(wad_path_hash(COMPANION), vec![1; 40])],
    );
    write_wad(&game.0.join("UI.wad.client"), &[(9, vec![1; 40])]);
    assert!(loot_donors(&hosts_of(&game.0)).is_empty());
    assert!(loot_donors(&HostIndex::new()).is_empty());
}

#[test]
fn no_loot_image_lends_its_slot_when_the_bins_that_exclude_some_are_missing_or_unreadable() {
    let donors_with = |global_users: &[(u64, Vec<u8>)], ui_users: &[(u64, Vec<u8>)]| {
        let game = game();
        let mut global = vec![
            (LISTED_BY[0], naming(&[COMPANION])),
            (wad_path_hash(COMPANION), vec![1; 40]),
        ];
        global.extend_from_slice(global_users);
        write_wad(&game.0.join("Global.wad.client"), &global);
        let mut ui = vec![(9, vec![1; 40])];
        ui.extend_from_slice(ui_users);
        write_wad(&game.0.join("UI.wad.client"), &ui);
        loot_donors(&hosts_of(&game.0)).len()
    };
    let first = (ALSO_USED_BY_GLOBAL[0], naming(&[]));
    let second = (ALSO_USED_BY_GLOBAL[1], naming(&[]));
    let ui = (ALSO_USED_BY_UI[0], naming(&[]));
    let both = [first.clone(), second.clone()];
    assert_eq!(donors_with(&both, std::slice::from_ref(&ui)), 1);
    assert_eq!(
        donors_with(std::slice::from_ref(&first), std::slice::from_ref(&ui)),
        0
    );
    assert_eq!(donors_with(&both, &[]), 0);
    let broken = [first, (second.0, b"PROP cut".to_vec())];
    assert_eq!(donors_with(&broken, &[ui]), 0);
}

#[test]
fn a_loot_image_the_mod_names_or_that_lives_outside_global_lends_nothing() {
    let dir = Path::new("game");
    let loot = HashMap::from([
        (wad_path_hash(COMPANION), COMPANION.to_owned()),
        (wad_path_hash(OTHER_FOLDER), OTHER_FOLDER.to_owned()),
    ]);
    let hosts = hosts_of(dir);
    let left = |named: &HashSet<u64>| {
        CandidatePool::default()
            .with_loot(&hosts, &loot, named)
            .left(LOOT_TIER)
    };
    assert_eq!(left(&HashSet::new()), 1);
    assert_eq!(left(&HashSet::from([wad_path_hash(COMPANION)])), 0);
}
