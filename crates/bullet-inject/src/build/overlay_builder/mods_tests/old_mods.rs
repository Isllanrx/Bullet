use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use bullet_wad::hash::{mount_name, wad_path_hash};
use bullet_wad::prop::is_prop;
use bullet_wad::prop::parse_prop_file;
use bullet_wad::prop::tree::{parse_fields, record_text_fields, to_current_types};

use super::super::mods::game_field_shapes;
use super::super::{get_or_index_game, plan_entries};
use crate::build::mod_compat::{Repairer, game_hash_set, mod_hashes, mod_wads};
use crate::build::wadalign::borrow::prop_file_references;

const ASSETS: [&str; 9] = [
    ".tex", ".dds", ".skn", ".skl", ".anm", ".scb", ".sco", ".bnk", ".wpk",
];

fn variable(name: &str) -> PathBuf {
    PathBuf::from(std::env::var(name).unwrap_or_else(|_| panic!("set {name}")))
}

#[test]
#[ignore = "repairs the mods it reads; set BULLET_GAME_DIR and BULLET_OLD_MODS_DIR to a copy"]
fn old_mods_are_planned_with_the_types_of_the_installed_game() {
    let game_dir = variable("BULLET_GAME_DIR");
    let mods_dir = variable("BULLET_OLD_MODS_DIR");
    let game = get_or_index_game(&game_dir).expect("index");
    let hashes = game_hash_set(&game);
    let mut repairer = Repairer::new(&game, &hashes);
    let mut wrong = Vec::new();
    for folder in std::fs::read_dir(&mods_dir).expect("mods") {
        let name = folder
            .expect("mod")
            .file_name()
            .to_string_lossy()
            .into_owned();
        let started = Instant::now();
        let wads = mod_wads(&mods_dir.join(&name));
        let own = mod_hashes(&wads);
        for wad in &wads {
            if let Err(e) = repairer.repair(wad, &own) {
                println!("{name}: not repaired: {e}");
            }
        }
        let repaired_ms = started.elapsed().as_millis();
        let started = Instant::now();
        let plan = match plan_entries(
            &game_dir,
            &mods_dir,
            std::slice::from_ref(&name),
            &AtomicBool::new(false),
        ) {
            Ok(plan) => plan,
            Err(e) => {
                println!("{name}: refused: {e}");
                continue;
            }
        };
        let own: HashSet<u64> = plan.iter().map(|entry| entry.path_hash).collect();
        let resolves =
            |hash: u64| own.contains(&hash) || game.values().any(|wad| wad.contains(hash));
        let (mut left, mut missing) = (0usize, BTreeSet::new());
        let mut bins: BTreeMap<String, Vec<(u64, Vec<u8>)>> = BTreeMap::new();
        for entry in &plan {
            let Some(data) = entry.decoded().filter(|data| is_prop(data)) else {
                continue;
            };
            let (_, texts) = prop_file_references(&data).expect("references");
            for text in texts {
                let text = String::from_utf8_lossy(&text).to_ascii_lowercase();
                if ASSETS.iter().any(|kind| text.ends_with(kind)) && !resolves(wad_path_hash(&text))
                {
                    missing.insert(text);
                }
            }
            let wad = entry.wad_relpath.file_name().unwrap_or_default();
            let mount = mount_name(&wad.to_string_lossy());
            bins.entry(mount).or_default().push((entry.path_hash, data));
        }
        let mut objects = 0usize;
        for (mount, bins) in &bins {
            let Some(game_wad) = game.get(mount) else {
                continue;
            };
            let mut wanted = HashSet::new();
            for (_, data) in bins {
                record_text_fields(data, &mut wanted).expect("fields");
            }
            let hashes = bins.iter().map(|(hash, _)| *hash);
            let shapes = game_field_shapes(game_wad, mount, hashes, &wanted).expect("shapes");
            for (hash, data) in bins {
                if let Ok(Some((_, count))) = to_current_types(data, &shapes, &[]) {
                    wrong.push(format!("{name} {mount} {hash:016x}: {count}"));
                }
                for object in parse_prop_file(data).expect("bin").entries {
                    objects += 1;
                    let fields = parse_fields(&object.body).expect("object");
                    left += usize::from(shapes.needs_texts(object.class_hash, &fields));
                }
            }
        }
        println!(
            "{name}: planned={} objects={objects} unknown_references={left} missing_assets={} {:?} repair_ms={repaired_ms} plan_ms={}",
            plan.len(),
            missing.len(),
            missing.iter().take(6).collect::<Vec<_>>(),
            started.elapsed().as_millis()
        );
    }
    assert_eq!(wrong, Vec::<String>::new());
}
