use super::*;
use bullet_wad::align::SlotSpec;
use bullet_wad::prop::{PropFile, serialize_prop_file};
use bullet_wad::writer::{Payload, WadWriter, WriterEntry};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

fn make_inp(path: &str, path_hash: Option<u64>, data: &[u8]) -> WadAlignInput {
    WadAlignInput {
        path: path.into(),
        data: data.to_vec(),
        path_hash,
        wad_relpath: None,
        compression: bullet_wad::wad::CompressionType::Zstd,
        uncompressed_size: data.len(),
        checksum: 0,
    }
}

fn inp(path: &str, data: &[u8]) -> WadAlignInput {
    make_inp(path, None, data)
}

fn inp_hash(hash: u64, data: &[u8]) -> WadAlignInput {
    make_inp("", Some(hash), data)
}

#[test]
fn wad_align_input_path_field() {
    let e = inp("Champions/Aatrox.wad.client", &[1, 2, 3]);
    assert_eq!(e.path, "Champions/Aatrox.wad.client");
    assert_eq!(e.data.len(), 3);
    assert!(e.path_hash.is_none());
}

#[test]
fn wad_align_input_hash_override() {
    let e = inp_hash(0xdeadbeef_cafebabe, &[7, 8]);
    assert_eq!(e.path_hash, Some(0xdeadbeef_cafebabe));
    assert!(e.path.is_empty());
}

#[test]
fn patch_key_deterministic() {
    let entries = vec![inp("a.wad", &[1]), inp("b.wad", &[2, 3])];
    assert_eq!(patch_key(&entries), patch_key(&entries));
}

#[test]
fn patch_key_differs_on_different_path() {
    assert_ne!(
        patch_key(&[inp("x.wad", &[1])]),
        patch_key(&[inp("y.wad", &[1])])
    );
}

#[test]
fn patch_key_hash_override_differs_from_path() {
    let with_hash = vec![inp_hash(0xdeadbeef_cafebabe, &[1])];
    let with_path = vec![inp("some/path.bin", &[1])];
    assert_ne!(patch_key(&with_hash), patch_key(&with_path));
}

#[test]
fn patch_key_same_hash_override_same_key() {
    let a = vec![inp_hash(42, &[1])];
    let b = vec![inp_hash(42, &[1])];
    assert_eq!(patch_key(&a), patch_key(&b));
}

#[test]
fn build_patch_cancel_returns_cancelled() {
    let dir = Path::new("/nonexistent");
    let cancel = AtomicBool::new(true);
    let result = build_patch(dir, &[], &SlotKeys::new(), &cancel);
    assert!(matches!(result, Err(InjectError::Cancelled)));
}

#[test]
fn build_patch_missing_dir_returns_empty_or_error() {
    let dir = Path::new("/nonexistent/game/that/does/not/exist");
    let cancel = AtomicBool::new(false);
    let result = build_patch(dir, &[inp("a.wad", &[42])], &SlotKeys::new(), &cancel);
    if let Ok((p, _)) = result {
        assert!(p.is_empty());
    }
}

#[test]
fn wad_align_patch_default_is_empty() {
    let p = WadAlignPatch::default();
    assert!(p.is_empty());
    assert_eq!(p.slot_count(), 0);
}

fn patch_against(slot_checksum: u64, payload: &[u8]) -> (WadAlignPatch, PatchStats) {
    let path = "data/characters/zed/skins/skin0.bin";
    let wad = PathBuf::from("Champions/Zed.wad.client");
    let held = host_index::HostSlot {
        wad_path: wad.clone(),
        path_hash: wad_path_hash(path),
        data_offset: 0x100,
        spec: SlotSpec {
            csz: 40,
            usz: 40,
            checksum: slot_checksum,
            kind: bullet_wad::wad::CompressionType::Zstd,
        },
        shared: false,
    };
    let hosts = host_index::HostIndex::from([("zed".to_owned(), vec![held])]);
    let mut entries = [plan::ModEntry {
        path: path.to_owned(),
        hash: wad_path_hash(path),
        game_wad: Some(wad),
        data: payload.to_vec(),
        compression: bullet_wad::wad::CompressionType::Raw,
        uncompressed_size: payload.len(),
        checksum: 7,
    }];
    let cancel = AtomicBool::new(false);
    let first = plan::compute(&hosts, &entries, &cancel).expect("plan");
    let pass = borrow::run_in(None, &hosts, &mut entries, first, &cancel).expect("pass");
    patch_of(&hosts, &entries, pass, std::time::Instant::now(), &cancel).expect("patch")
}

#[test]
fn a_bin_equal_to_the_game_alone_gives_an_empty_patch() {
    let bin = serialize_prop_file(&PropFile {
        version: 3,
        links: vec!["data/characters/zed/zed.bin".to_owned()],
        entries: Vec::new(),
    })
    .expect("BIN");
    let (patch, stats) = patch_against(7, &bin);
    assert!(patch.is_empty());
    assert_eq!(stats.unplaced, Vec::<String>::new());
}

#[test]
fn a_mod_that_reaches_no_slot_still_reports_what_it_lost() {
    let (patch, stats) = patch_against(1, &[5u8; 900]);
    assert!(patch.is_empty());
    assert_eq!(stats.entries, 1);
    assert_eq!(stats.unplaced.len(), 1);
}

fn archive(game: &Path, champion: &str, files: &[(&str, usize)]) {
    let mut writer = WadWriter::default();
    for (path, size) in files {
        let stored = zstd::bulk::compress(&noise(*size, 1), 3).expect("zstd");
        writer.insert(
            wad_path_hash(path),
            WriterEntry {
                kind: 3,
                subchunk_count: 0,
                first_subchunk: 0,
                uncompressed_size: *size as u64,
                checksum: bullet_wad::hash::content_checksum(&stored),
                payload: Payload::Memory(Arc::from(stored)),
            },
        );
    }
    let path = game.join(champion_wad(champion));
    std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
    std::fs::write(path, writer.to_bytes().expect("wad")).expect("write");
}

fn champion_wad(champion: &str) -> String {
    format!("DATA/FINAL/Champions/{champion}.wad.client")
}

fn noise(len: usize, seed: u32) -> Vec<u8> {
    let mut state = seed;
    (0..len)
        .map(|_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 24) as u8
        })
        .collect()
}

fn mod_file(champion: &str, path: &str, data: Vec<u8>) -> WadAlignInput {
    WadAlignInput {
        path: path.to_owned(),
        path_hash: None,
        wad_relpath: Some(PathBuf::from(champion_wad(champion))),
        compression: bullet_wad::wad::CompressionType::Raw,
        uncompressed_size: data.len(),
        checksum: 7,
        data,
    }
}

#[test]
fn a_champion_whose_main_skin_fits_nowhere_keeps_the_game_look_and_the_others_apply() {
    let skin0 = "data/characters/ahri/skins/skin0.bin";
    let ahri_mesh = "assets/characters/ahri/skins/base/ahri.skn";
    let zed_mesh = "assets/characters/zed/skins/base/zed.skn";
    let game = std::env::temp_dir().join(format!("bullet-base-look-{}", std::process::id()));
    std::fs::remove_dir_all(&game).ok();
    archive(&game, "Ahri", &[(skin0, 40), (ahri_mesh, 4_000)]);
    archive(&game, "Zed", &[(zed_mesh, 4_000)]);
    std::fs::write(game.join("League of Legends.exe"), b"exe").expect("exe");
    let entries = [
        mod_file("Ahri", skin0, noise(9_000, 2)),
        mod_file("Ahri", ahri_mesh, noise(1_000, 3)),
        mod_file("Zed", zed_mesh, noise(1_000, 4)),
    ];

    let built = build_patch(&game, &entries, &SlotKeys::new(), &AtomicBool::new(false));
    std::fs::remove_dir_all(&game).ok();
    let (patch, stats) = built.expect("patch");

    let written: Vec<&Path> = patch.wads.keys().map(PathBuf::as_path).collect();
    assert_eq!(written, [game.join(champion_wad("Zed")).as_path()]);
    assert!(stats.base_look);
    assert_eq!(stats.entries, 3);
    assert_eq!(stats.unplaced.len(), 2, "{:?}", stats.unplaced);
}
