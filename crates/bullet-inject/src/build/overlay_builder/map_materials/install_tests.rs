use super::*;

fn folder(name: &str) -> PathBuf {
    PathBuf::from(std::env::var(name).expect("the folder named in the ignore reason"))
}

fn objects(bytes: &[u8]) -> BTreeMap<u32, bullet_wad::prop::PropEntry> {
    parse_prop_file(bytes)
        .expect("materials")
        .entries
        .into_iter()
        .map(|entry| (entry.key_hash, entry))
        .collect()
}

#[test]
#[ignore = "reads the installed game; set BULLET_GAME_DIR, BULLET_MODS_DIR and BULLET_MOD"]
fn test_every_material_of_a_real_map_mod_is_in_the_planned_files() {
    let (game_dir, mods_dir) = (folder("BULLET_GAME_DIR"), folder("BULLET_MODS_DIR"));
    let name = std::env::var("BULLET_MOD").expect("the staged mod");
    let started = Instant::now();
    let planned = plan_entries(&game_dir, &mods_dir, &[name], &AtomicBool::new(false))
        .expect("plan the real mod");
    println!("planned in {} ms", started.elapsed().as_millis());
    let decoded = |hash: u64| {
        planned
            .iter()
            .find(|entry| entry.path_hash == hash)
            .and_then(OverlayEntry::decoded)
    };
    let game = get_or_index_game(&game_dir).expect("index");
    let mut checked = 0;
    for (mount, game_wad) in game.iter() {
        let list = wad_path_hash(&format!("data/maps/shipping/{mount}/{mount}.bin"));
        if !game_wad.contains(list) {
            continue;
        }
        let (map_wad, maps) = MapWad::open(&game_wad.path, list).expect("map files");
        for map in maps {
            let Some(geometry) = decoded(map.geometry) else {
                continue;
            };
            let original = map_wad.wad.read(map.materials).expect("read").expect("bin");
            let result = decoded(map.materials).unwrap_or_else(|| original.clone());
            let (original, present) = (objects(&original), objects(&result));
            let wanted = map_names::<4>(&geometry);
            assert!(!wanted.is_empty(), "{}", map.name);
            for material in &wanted {
                assert!(
                    present.contains_key(&prop_key_hash(material)),
                    "{}: {material}",
                    map.name
                );
            }
            let same = present
                .iter()
                .filter(|(key, entry)| original.get(key) == Some(entry))
                .count();
            let changed = present
                .iter()
                .filter(|(key, entry)| original.get(key).is_some_and(|game| game != *entry))
                .count();
            println!(
                "{}: {} materials named, {} objects ({same} of the game unchanged, {changed} changed, {} added, {} left out), {} B",
                map.name,
                wanted.len(),
                present.len(),
                present.len() - same - changed,
                original.len() - same - changed,
                result.len(),
            );
            checked += 1;
        }
    }
    assert!(checked > 0, "the mod replaces no map geometry");
}
