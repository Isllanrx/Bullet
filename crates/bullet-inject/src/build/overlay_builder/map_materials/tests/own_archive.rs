use super::*;

#[test]
fn a_cancelled_plan_stops_before_the_materials_are_completed() {
    let root = TempDir::new("materials_cancel");
    let game_dir = game(&root.0, &winter_geometry());
    let mods = root.0.join("mods");
    let rift = make_mod(&mods, "rift").join("WAD").join("Map11.wad.client");
    write_wad(&rift, &[(path_of(WINTER, "mapgeo"), base_geometry())]);
    let index = get_or_index_game(&game_dir).expect("index");
    let mut queue = vec![index_mod(&mods.join("rift"), "rift").expect("mod")];

    let result = complete_map_materials(&index, &mut queue, &AtomicBool::new(true));

    assert!(matches!(result, Err(InjectError::Cancelled)));
    let entries = &queue[0].mounts["map11"].entries;
    assert!(!entries.contains_key(&wad_path_hash(&path_of(WINTER, "materials.bin"))));
}

#[test]
fn a_refused_geometry_in_an_archive_of_its_own_name_stays_out_and_the_rest_applies() {
    let root = TempDir::new("own_archive_refused");
    let game = game(&root.0, &winter_geometry());
    let mods = root.0.join("mods");
    let rift = make_mod(&mods, "rift").join("WAD").join("MyMap.wad.client");
    write_wad(
        &rift,
        &[
            (
                path_of(WINTER, "mapgeo"),
                geometry(&["Maps/Kit/nobody".to_owned()]),
            ),
            ("assets/own.tex".to_owned(), b"own texture".to_vec()),
        ],
    );
    let skin = make_mod(&mods, "skin").join("WAD").join("Map11.wad.client");
    write_wad(&skin, &[("terrain".to_owned(), b"new terrain".to_vec())]);
    let names = ["rift".to_owned(), "skin".to_owned()];
    for merge in [Merge::Overlay, Merge::EntriesOnly] {
        let (_, overlay, _) =
            plan(&game, &mods, &names, &AtomicBool::new(false), merge).expect("plan");
        let entries = overlay["map11"].writer.to_bytes().expect("wad");
        let out = root.0.join("planned.wad.client");
        std::fs::write(&out, entries).expect("write");
        let wad = WadFile::open(&out).expect("open");
        let read = |name: &str| wad.read(wad_path_hash(name)).expect("read");
        assert_eq!(read("terrain"), Some(b"new terrain".to_vec()));
        assert_ne!(
            read(&path_of(WINTER, "mapgeo")),
            Some(geometry(&["Maps/Kit/nobody".to_owned()]))
        );
    }
}
