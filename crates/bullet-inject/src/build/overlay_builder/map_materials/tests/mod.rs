mod own_archive;

use super::super::tests::{TempDir, make_mod};
use super::*;
use bullet_wad::prop::PropEntry;

type Files = Vec<(String, Vec<u8>)>;

const MATERIAL: &str = "StaticMaterialDef";
const CONTAINER: &str = "MapContainer";
const LIST: &str = "data/maps/shipping/map11/map11.bin";
const WINTER: &str = "maps/mapgeometry/map11/winter";
const BASE: &str = "maps/mapgeometry/map11/base";
const TWIN: &str = "maps/mapgeometry/map11/twin";

fn noise(seed: &str, len: usize) -> String {
    let mut state = prop_key_hash(seed) | 1;
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            char::from(b'0' + (state % 64) as u8)
        })
        .collect()
}

fn object(class: &str, name: &str, text: &str, links: &[&str]) -> PropEntry {
    let mut body = (1 + links.len() as u16).to_le_bytes().to_vec();
    body.extend_from_slice(&7u32.to_le_bytes());
    body.push(16);
    body.extend_from_slice(&(text.len() as u16).to_le_bytes());
    body.extend_from_slice(text.as_bytes());
    for (field, link) in (8u32..).zip(links) {
        body.extend_from_slice(&field.to_le_bytes());
        body.push(0x84);
        body.extend_from_slice(&prop_key_hash(link).to_le_bytes());
    }
    PropEntry {
        class_hash: prop_key_hash(class),
        key_hash: prop_key_hash(name),
        body,
    }
}

fn material(name: &str) -> PropEntry {
    object(MATERIAL, name, &noise(name, 200), &[])
}

fn bin(entries: Vec<PropEntry>) -> Vec<u8> {
    serialize_prop_file(&PropFile {
        version: 3,
        links: Vec::new(),
        entries,
    })
    .expect("bin")
}

fn geometry(names: &[String]) -> Vec<u8> {
    let mut out = b"OEGM\x12\0\0\0".to_vec();
    for name in names {
        out.extend_from_slice(&(name.len() as u32).to_le_bytes());
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(&[0xff; 9]);
    }
    out
}

fn named(kind: &str, count: usize) -> Vec<String> {
    (0..count).map(|n| format!("Maps/Kit/{kind}_{n}")).collect()
}

fn write_wad(path: &Path, files: &[(String, Vec<u8>)]) {
    let mut writer = WadWriter::default();
    for (name, bytes) in files {
        writer.insert(
            wad_path_hash(name),
            optimal_raw(bytes.clone()).expect("entry"),
        );
    }
    std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
    std::fs::write(path, writer.to_bytes().expect("wad")).expect("write");
}

fn path_of(map: &str, extension: &str) -> String {
    format!("data/{map}.{extension}")
}

fn winter_materials() -> Vec<PropEntry> {
    let mut entries = vec![object(
        CONTAINER,
        WINTER,
        &noise("container", 300),
        &["Maps/Kit/linked"],
    )];
    entries.push(material("Maps/Kit/linked"));
    for name in named("common", 20)
        .iter()
        .chain(&named("winter", 10))
        .chain(&named("spare", 30))
    {
        entries.push(material(name));
    }
    entries
}

fn base_materials() -> Vec<PropEntry> {
    let mut entries = vec![
        object(CONTAINER, BASE, "base container", &[]),
        object("VfxSystemDefinitionData", "Maps/Kit/helper", "helper", &[]),
    ];
    entries.extend(named("common", 20).iter().map(|name| material(name)));
    entries.extend(
        named("base", 5)
            .iter()
            .map(|name| object(MATERIAL, name, &noise(name, 200), &["Maps/Kit/helper"])),
    );
    entries
}

fn base_geometry() -> Vec<u8> {
    let mut names = named("common", 20);
    names.extend(named("base", 5));
    geometry(&names)
}

fn winter_geometry() -> Vec<u8> {
    let mut names = named("common", 20);
    names.extend(named("winter", 10));
    geometry(&names)
}

fn full_geometry() -> Vec<u8> {
    let mut names = named("common", 20);
    names.extend(named("winter", 10));
    names.extend(named("spare", 30));
    let mut bytes = geometry(&names);
    bytes.extend_from_slice(noise("terrain", 4_000).as_bytes());
    bytes
}

fn game(root: &Path, geometry: &[u8]) -> PathBuf {
    let game = root.join("Game");
    write_wad(
        &game
            .join("DATA")
            .join("FINAL")
            .join("Maps")
            .join("Shipping")
            .join("Map11.wad.client"),
        &[
            (
                LIST.to_owned(),
                bin(vec![
                    object("Skin", "a", "Maps/MapGeometry/Map11/Winter", &[]),
                    object("Skin", "b", "Maps/MapGeometry/Map11/Base", &[]),
                    object("Skin", "c", "Maps/MapGeometry/Map11/Twin", &[]),
                ]),
            ),
            (path_of(WINTER, "mapgeo"), geometry.to_vec()),
            (path_of(WINTER, "materials.bin"), bin(winter_materials())),
            (path_of(TWIN, "mapgeo"), geometry.to_vec()),
            (path_of(TWIN, "materials.bin"), bin(winter_materials())),
            (path_of(BASE, "mapgeo"), base_geometry()),
            (path_of(BASE, "materials.bin"), bin(base_materials())),
            ("terrain".to_owned(), b"map terrain".to_vec()),
        ],
    );
    std::fs::write(game.join("League of Legends.exe"), b"exe").expect("exe");
    game
}

fn planned(name: &str, mods: &[(&str, Files)]) -> BTreeMap<u64, Vec<u8>> {
    planned_over(name, &winter_geometry(), mods)
}

fn planned_over(
    name: &str,
    game_geometry: &[u8],
    mods: &[(&str, Files)],
) -> BTreeMap<u64, Vec<u8>> {
    let root = TempDir::new(name);
    let game = game(&root.0, game_geometry);
    let mods_dir = root.0.join("mods");
    let mut names = Vec::new();
    for (mod_name, files) in mods {
        let dir = make_mod(&mods_dir, mod_name);
        write_wad(&dir.join("WAD").join("Map11.wad.client"), files);
        names.push((*mod_name).to_owned());
    }
    let (_, overlay, _) = plan(
        &game,
        &mods_dir,
        &names,
        &AtomicBool::new(false),
        Merge::Overlay,
    )
    .expect("plan");
    let out = root.0.join("planned.wad.client");
    let Some(map) = overlay.get("map11") else {
        return BTreeMap::new();
    };
    std::fs::write(&out, map.writer.to_bytes().expect("wad")).expect("write");
    let wad = WadFile::open(&out).expect("open");
    wad.toc()
        .map(|entry| entry.path_hash)
        .map(|hash| (hash, wad.read(hash).expect("read").expect("present")))
        .collect()
}

fn objects(bytes: &[u8]) -> BTreeMap<u32, PropEntry> {
    parse_prop_file(bytes)
        .expect("materials")
        .entries
        .into_iter()
        .map(|entry| (entry.key_hash, entry))
        .collect()
}

fn holds(objects: &BTreeMap<u32, PropEntry>, names: &[String]) -> bool {
    names
        .iter()
        .all(|name| objects.contains_key(&prop_key_hash(name)))
}

#[test]
fn test_a_mod_with_only_the_geometry_gets_the_materials_that_geometry_names() {
    let files = planned(
        "geometry_only",
        &[("rift", vec![(path_of(WINTER, "mapgeo"), base_geometry())])],
    );
    let bytes = &files[&wad_path_hash(&path_of(WINTER, "materials.bin"))];
    let result = objects(bytes);
    assert!(holds(&result, &named("common", 20)));
    assert!(
        holds(&result, &named("base", 5)),
        "the materials only the new geometry names were added"
    );
    assert!(
        holds(&result, &["Maps/Kit/helper".to_owned()]),
        "what an added material links to comes with it"
    );
    assert!(
        holds(&result, &named("winter", 10)),
        "the game's own geometry still finds every material it names"
    );
    assert!(
        holds(&result, &["Maps/Kit/linked".to_owned()]),
        "a material another object links to stays"
    );
    let before = bin(winter_materials());
    assert!(bytes.len() <= before.len(), "it fits the slot of the game");
    let original = objects(&before);
    assert!(
        original[&prop_key_hash(WINTER)] == result[&prop_key_hash(WINTER)],
        "the container of the map stays"
    );
    assert!(
        !result.contains_key(&prop_key_hash(BASE)),
        "the container of the other map is not copied"
    );
    let kept = result
        .iter()
        .filter(|(key, entry)| original.get(key) == Some(entry))
        .count();
    assert_eq!(
        kept + 6,
        result.len(),
        "every other object is the game's, byte for byte"
    );
    assert!(
        original.len() - kept <= 8,
        "only as many unnamed materials left as the added ones need: {}",
        original.len() - kept
    );
}

#[test]
fn test_a_geometry_whose_materials_are_all_there_changes_nothing_else() {
    let files = planned(
        "complete",
        &[(
            "rift",
            vec![(path_of(WINTER, "mapgeo"), geometry(&named("common", 20)))],
        )],
    );
    assert_eq!(
        files[&wad_path_hash(&path_of(WINTER, "materials.bin"))],
        bin(winter_materials())
    );
    assert_eq!(
        files[&wad_path_hash(&path_of(WINTER, "mapgeo"))],
        geometry(&named("common", 20))
    );
}

#[test]
fn test_the_materials_file_of_the_mod_is_completed_not_replaced() {
    let own = |text: &str| {
        let mut entries = winter_materials();
        entries.truncate(22);
        entries[2] = object(MATERIAL, "Maps/Kit/common_0", text, &[]);
        bin(entries)
    };
    let geometry = (path_of(WINTER, "mapgeo"), base_geometry());
    let materials = (path_of(WINTER, "materials.bin"), own("recoloured"));
    for (name, mods) in [
        (
            "own_materials",
            vec![("rift", vec![geometry.clone(), materials.clone()])],
        ),
        (
            "materials_of_another_mod",
            vec![("rift", vec![geometry]), ("colours", vec![materials])],
        ),
    ] {
        let files = planned(name, &mods);
        let result = objects(&files[&wad_path_hash(&path_of(WINTER, "materials.bin"))]);
        assert!(holds(&result, &named("base", 5)), "{name}");
        assert!(
            result[&prop_key_hash("Maps/Kit/common_0")]
                == object(MATERIAL, "Maps/Kit/common_0", "recoloured", &[]),
            "{name}: the object the mod changed stays the mod's"
        );
    }
}

#[test]
fn test_a_geometry_with_a_material_no_map_file_has_is_left_out() {
    let mut names = named("common", 20);
    names.extend(named("nowhere", 4));
    let files = planned(
        "nowhere",
        &[(
            "rift",
            vec![
                (path_of(WINTER, "mapgeo"), geometry(&names)),
                ("terrain".to_owned(), b"new terrain".to_vec()),
            ],
        )],
    );
    assert_eq!(files[&wad_path_hash("terrain")], b"new terrain");
    assert_eq!(
        files[&wad_path_hash(&path_of(WINTER, "mapgeo"))],
        winter_geometry(),
        "the match keeps the game's own geometry"
    );
    assert_eq!(
        files[&wad_path_hash(&path_of(WINTER, "materials.bin"))],
        bin(winter_materials())
    );
}

#[test]
fn test_materials_of_the_games_own_geometry_leave_only_when_that_geometry_is_replaced() {
    let mut large = base_geometry();
    large.extend_from_slice(noise("large", 9_000).as_bytes());
    for (name, maps, new, completed) in [
        ("both_names", vec![WINTER, TWIN], base_geometry(), true),
        ("one_name_of_the_slot", vec![WINTER], base_geometry(), false),
        ("too_large", vec![WINTER, TWIN], large, false),
    ] {
        let mod_files = maps
            .iter()
            .map(|map| (path_of(map, "mapgeo"), new.clone()))
            .collect();
        let files = planned_over(name, &full_geometry(), &[("rift", mod_files)]);
        for map in maps {
            let geometry = files.get(&wad_path_hash(&path_of(map, "mapgeo")));
            let materials = files.get(&wad_path_hash(&path_of(map, "materials.bin")));
            if completed {
                let result = objects(materials.expect("materials"));
                assert_eq!(geometry, Some(&new), "{name}");
                assert!(holds(&result, &named("common", 20)), "{name}");
                assert!(holds(&result, &named("base", 5)), "{name}");
            } else {
                assert!(geometry.is_none_or(|bytes| *bytes == full_geometry()));
                assert!(materials.is_none_or(|bytes| *bytes == bin(winter_materials())));
            }
        }
    }
}
