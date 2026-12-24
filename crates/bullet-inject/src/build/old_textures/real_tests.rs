use super::tests::Install;
use super::*;
use std::path::{Path, PathBuf};

use bullet_wad::prop::parse_prop_links;
use bullet_wad::writer::optimal_stored;
use bullet_wad::{WadFile, WadWriter, tex_to_dds};

const BC1: u8 = 10;
const BC3: u8 = 12;
const TEX_HEADER: usize = 12;

fn variable(name: &str) -> PathBuf {
    PathBuf::from(std::env::var(name).unwrap_or_else(|_| panic!("set {name}")))
}

fn packed(path: &Path) -> Entries {
    let wad = WadFile::open(path).expect("mod");
    let mut entries = Entries::new();
    for entry in wad.toc() {
        let stored = wad.read_raw(entry).expect("read");
        let decode = || Ok(wad.read(entry.path_hash)?.unwrap_or_default());
        entries.insert(
            entry.path_hash,
            optimal_stored(entry, stored, decode).expect("pack"),
        );
    }
    entries
}

fn texture_of(wad: &WadFile, format: u8) -> (String, Vec<u8>) {
    (0..100)
        .map(|skin| wad_path_hash(&format!("data/characters/zed/skins/skin{skin}.bin")))
        .filter_map(|bin| wad.read(bin).expect("read"))
        .flat_map(|bin| {
            let linked = parse_prop_links(&bin).expect("links");
            let linked = linked
                .iter()
                .filter_map(|link| wad.read(wad_path_hash(link)).expect("read"));
            linked.chain([bin.clone()]).collect::<Vec<_>>()
        })
        .flat_map(|bin| prop_file_references(&bin).expect("bin").1)
        .filter_map(|text| String::from_utf8(text).ok())
        .filter(|text| text.to_ascii_lowercase().ends_with(".tex"))
        .find_map(|name| {
            let tex = wad.read(wad_path_hash(&name)).expect("read")?;
            (tex[9] == format && tex[11] == 1 && tex.len() > 4096).then_some((name, tex))
        })
        .expect("a texture of this format")
}

#[test]
#[ignore = "reads the installed game; set BULLET_GAME_DIR and BULLET_MOD_WAD"]
fn textures_of_the_installed_game_come_back_unchanged_from_the_old_format() {
    let game_dir = variable("BULLET_GAME_DIR");
    let zed = WadFile::open(&game_dir.join("DATA/FINAL/Champions/Zed.wad.client")).expect("game");
    let donor = packed(&variable("BULLET_MOD_WAD"));
    for format in [BC1, BC3] {
        let (name, original) = texture_of(&zed, format);
        let old = wad_path_hash(&name.to_ascii_lowercase().replace(".tex", ".dds"));
        let new = wad_path_hash(&name);
        let mut changed = original.clone();
        let last = changed.len() - 1;
        changed[last - 7..].fill(0x5A);
        assert_ne!(changed, original);

        for (tex, planned) in [(&original, false), (&changed, true)] {
            let install = Install::new(&format!("real_{format}_{planned}"));
            let dds = tex_to_dds(tex).expect("dds");
            assert_eq!(&dds[128..], dds_body(tex));
            let mut entries = donor.clone();
            entries.remove(&new);
            entries.insert(old, optimal_raw(dds).expect("pack"));
            let mut writer = WadWriter::default();
            for (hash, entry) in &entries {
                writer.insert(*hash, entry.clone());
            }
            let path = install.0.join("mods/old/WAD/Zed.wad.client");
            std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
            std::fs::write(&path, writer.to_bytes().expect("wad")).expect("write");

            let game = crate::build::overlay_builder::get_or_index_game(&game_dir).expect("index");
            let mount = "zed".to_owned();
            let mut paths = Paths::new();
            let started = Instant::now();
            let mounts = [(&mount, &mut entries, &mut paths)];
            convert(&game, "old", mounts.into_iter(), &AtomicBool::new(false)).expect("convert");
            println!(
                "format {format} {name}: {} ms",
                started.elapsed().as_millis()
            );
            assert!(!entries.contains_key(&old));
            let moved = entries.get(&new).and_then(whole_payload);
            assert!(
                moved.as_ref() == Some(tex),
                "{name} differs after the conversion"
            );

            let plan = install.plan_with(&game_dir);
            assert!(!plan.contains_key(&old));
            assert_eq!(
                plan.get(&new).and_then(|entry| entry.decoded()).as_ref(),
                planned.then_some(tex),
                "only a texture that differs from the game's is planned"
            );
        }
    }
}

fn dds_body(tex: &[u8]) -> Vec<u8> {
    let (width, height) = (
        u32::from(u16::from_le_bytes([tex[4], tex[5]])),
        u32::from(u16::from_le_bytes([tex[6], tex[7]])),
    );
    let block = if tex[9] == BC1 { 8 } else { 16 };
    let mut end = tex.len();
    let mut body = Vec::new();
    for level in 0..=width.max(height).ilog2() {
        let blocks = |side: u32| (side >> level).max(1).div_ceil(4) as usize;
        let start = end - blocks(width) * blocks(height) * block;
        body.extend_from_slice(&tex[start..end]);
        end = start;
    }
    assert_eq!(end, TEX_HEADER);
    body
}

#[test]
#[ignore = "reads the installed game; set BULLET_GAME_DIR"]
fn every_texture_of_a_champion_wad_is_rebuilt_byte_for_byte() {
    let path = variable("BULLET_GAME_DIR").join("DATA/FINAL/Champions/Zed.wad.client");
    let wad = WadFile::open(&path).expect("game");
    let mut entries: Vec<(usize, u64)> = wad.toc().map(|e| (e.offset, e.path_hash)).collect();
    entries.sort_unstable();
    let mut rebuilt = 0;
    for (_, hash) in entries {
        let data = wad.read(hash).expect("read").expect("entry");
        if data.starts_with(b"TEX\0") {
            let dds = tex_to_dds(&data).expect("dds");
            assert!(dds_to_tex(&dds).expect("tex") == data, "{hash:016x}");
            rebuilt += 1;
        }
    }
    println!("{rebuilt} textures rebuilt");
    assert!(rebuilt > 0);
}

#[test]
#[ignore = "reads the installed game; set BULLET_GAME_DIR"]
fn known_bins_name_most_of_the_textures_a_game_wad_names() {
    let final_dir = variable("BULLET_GAME_DIR").join("DATA/FINAL");
    for relpath in [
        "Champions/Zed.wad.client",
        "Champions/Annie.wad.client",
        "Champions/Lux.wad.client",
        "Champions/Yasuo.wad.client",
    ] {
        let path = final_dir.join(relpath);
        let wad = WadFile::open(&path).expect("game");
        let mount = bullet_wad::hash::mount_name(relpath.rsplit('/').next().expect("name"));
        let game_wad = GameWad {
            relpath: PathBuf::from(relpath),
            path: path.clone(),
            names: wad.toc().map(|entry| entry.path_hash).collect(),
        };
        let started = Instant::now();
        let never = BTreeSet::from([0]);
        let errors = names::find(
            &game_wad,
            &mount,
            &never,
            &mut BTreeMap::new(),
            &AtomicBool::new(false),
        );
        let elapsed = started.elapsed().as_millis();
        assert_eq!(errors, Vec::<String>::new());

        let named: BTreeSet<u64> = crate::build::wadalign::borrow::scan_wad(&wad)
            .paths
            .into_iter()
            .filter(|(hash, _)| wad.contains(*hash))
            .filter_map(|(_, name)| {
                let stem = name.to_ascii_lowercase().strip_suffix(".tex")?.to_owned();
                Some(wad_path_hash(&format!("{stem}.dds")))
            })
            .collect();
        let mut found = BTreeMap::new();
        names::find(
            &game_wad,
            &mount,
            &named,
            &mut found,
            &AtomicBool::new(false),
        );
        println!(
            "{relpath}: {} of {} names, {elapsed} ms",
            found.len(),
            named.len()
        );
    }
}

#[test]
#[ignore = "reads the installed game; set BULLET_GAME_DIR and BULLET_MODS_DIR"]
fn installed_mods_without_renamed_textures_come_out_as_they_were() {
    let game_dir = variable("BULLET_GAME_DIR");
    let game = crate::build::overlay_builder::get_or_index_game(&game_dir).expect("index");
    for dir in std::fs::read_dir(variable("BULLET_MODS_DIR")).expect("mods") {
        let dir = dir.expect("mod").path();
        for path in crate::build::mod_compat::mod_wads(&dir) {
            if path.is_dir() {
                continue;
            }
            let file_name = path.file_name().expect("name").to_string_lossy();
            let mount = bullet_wad::hash::mount_name(&file_name);
            let mut entries = packed(&path);
            let sums = |entries: &Entries| -> Vec<(u64, u64, u64)> {
                let sum = |(h, e): (&u64, &WriterEntry)| (*h, e.checksum, e.uncompressed_size);
                entries.iter().map(sum).collect()
            };
            let before = sums(&entries);
            let started = Instant::now();
            let mounts = [(&mount, &mut entries, &mut Paths::new())];
            convert(&game, "real", mounts.into_iter(), &AtomicBool::new(false)).expect("convert");
            let elapsed = started.elapsed().as_micros();
            assert!(sums(&entries) == before, "{} changed", path.display());
            println!("{}: {} entries, {elapsed} us", path.display(), before.len());
        }
    }
}
