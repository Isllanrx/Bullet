use std::path::{Path, PathBuf};

use super::*;
use crate::build::overlay_builder::plan_entries;
use bullet_wad::WadWriter;

const CARD: &str = "assets/characters/zed/skins/base/zedloadscreen.tex";
const SKIN_CARD: &str = "assets/characters/zed/skins/skin03/zedloadscreen_3.tex";
const ICON: &str = "assets/characters/zed/hud/zed_circle.tex";

struct Install(PathBuf);

impl Install {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("bullet_cards_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir); // ignore-ok: fixture may not exist yet
        std::fs::create_dir_all(dir.join("mods/old/META")).expect("mod");
        std::fs::write(dir.join("mods/old/META/info.json"), "{}").expect("info");
        Self(dir)
    }

    fn plan(&self, game: &[(&str, Vec<u8>)], own: &[(&str, Vec<u8>)]) -> BTreeMap<u64, Vec<u8>> {
        let root = self.0.join("Game");
        write_wad(&root.join("DATA/FINAL/Champions/Zed.wad.client"), game);
        write_wad(&self.0.join("mods/old/WAD/Zed.wad.client"), own);
        let mods = ["old".to_owned()];
        plan_entries(&root, &self.0.join("mods"), &mods, &AtomicBool::new(false))
            .expect("plan")
            .into_iter()
            .map(|entry| (entry.path_hash, entry.decoded().expect("decoded")))
            .collect()
    }
}

impl Drop for Install {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0); // ignore-ok: fixture cleanup
    }
}

fn write_wad(path: &Path, files: &[(&str, Vec<u8>)]) {
    let mut writer = WadWriter::default();
    for (name, bytes) in files {
        writer.insert(
            wad_path_hash(name),
            optimal_raw(bytes.clone()).expect("pack"),
        );
    }
    std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
    std::fs::write(path, writer.to_bytes().expect("wad")).expect("write");
}

fn dxt1(width: u16, height: u16, fill: u8) -> Vec<u8> {
    let mut tex = b"TEX\0".to_vec();
    tex.extend_from_slice(&width.to_le_bytes());
    tex.extend_from_slice(&height.to_le_bytes());
    tex.extend_from_slice(&[1, 10, 0, 0]);
    tex.resize(12 + usize::from(width) * usize::from(height) / 2, fill);
    tex
}

fn size(files: &BTreeMap<u64, Vec<u8>>, name: &str) -> Option<(u32, u32)> {
    let info = tex_info(files.get(&wad_path_hash(name))?)?;
    Some((info.width, info.height))
}

#[test]
fn a_loading_picture_of_another_size_takes_the_size_of_the_game() {
    let install = Install::new("resized");
    let planned = install.plan(
        &[
            (CARD, dxt1(308, 560, 1)),
            (SKIN_CARD, dxt1(308, 560, 1)),
            (ICON, dxt1(64, 64, 1)),
        ],
        &[
            (CARD, dxt1(256, 512, 2)),
            (SKIN_CARD, dxt1(616, 1120, 2)),
            (ICON, dxt1(128, 128, 2)),
        ],
    );
    assert_eq!(size(&planned, CARD), Some((308, 560)));
    assert_eq!(size(&planned, SKIN_CARD), Some((308, 560)));
    assert_eq!(
        size(&planned, ICON),
        Some((128, 128)),
        "only loading pictures"
    );
}

#[test]
fn a_loading_picture_of_the_right_size_or_unreadable_stays_as_it_came() {
    let install = Install::new("kept");
    let (right, broken) = (dxt1(308, 560, 2), b"not a picture".to_vec());
    let planned = install.plan(
        &[(CARD, dxt1(308, 560, 1)), (SKIN_CARD, dxt1(308, 560, 1))],
        &[(CARD, right.clone()), (SKIN_CARD, broken.clone())],
    );
    assert_eq!(planned.get(&wad_path_hash(CARD)), Some(&right));
    assert_eq!(planned.get(&wad_path_hash(SKIN_CARD)), Some(&broken));
}
