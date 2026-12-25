use super::*;
use crate::build::wadalign::borrow::UNLOADED_DONOR_PATHS;
use crate::build::wadalign::host_index::HostSlot;
use bullet_wad::CompressionType;
use bullet_wad::align::SlotSpec;
use bullet_wad::hash::wad_path_hash;
use bullet_wad::prop::{PropEntry, PropFile, parse_prop_file, serialize_prop_file};
use bullet_wad::writer::{WadWriter, optimal_raw};

const AHRI: &str = "Champions/Ahri.wad.client";
const XAYAH: &str = "Champions/Xayah.wad.client";
const GLOBAL: &str = "Global.wad.client";

fn slot(wad: &str, path: &str, offset: u64, csz: usize, usz: usize) -> HostSlot {
    HostSlot {
        wad_path: PathBuf::from(wad),
        path_hash: wad_path_hash(path),
        data_offset: offset,
        spec: SlotSpec {
            csz,
            usz,
            checksum: 0x5151_0000 + offset,
            kind: CompressionType::Zstd,
        },
        shared: false,
    }
}

fn hosts(slots: Vec<HostSlot>) -> HostIndex {
    let mut hosts = HostIndex::new();
    for slot in slots {
        let name = slot.wad_path.to_string_lossy().to_lowercase();
        let mount = name
            .trim_start_matches("champions/")
            .trim_end_matches(".wad.client");
        hosts.entry(mount.to_owned()).or_default().push(slot);
    }
    hosts
}

fn donors(count: usize, csz: usize, usz: usize) -> Vec<HostSlot> {
    UNLOADED_DONOR_PATHS[..count]
        .iter()
        .zip(1u64..)
        .map(|(path, i)| slot(GLOBAL, path, i << 20, csz, usz))
        .collect()
}

fn entry(path: &str, payload: &[u8]) -> ModEntry {
    ModEntry {
        path: path.to_owned(),
        hash: wad_path_hash(path),
        game_wad: Some(PathBuf::from(AHRI)),
        data: zstd::bulk::compress(payload, 3).expect("zstd"),
        compression: CompressionType::Zstd,
        uncompressed_size: payload.len(),
        checksum: 1,
    }
}

fn text(len: usize, seed: u32) -> Vec<u8> {
    let mut state = seed;
    (0..len)
        .map(|_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            b'a' + (state >> 24) as u8 % 26
        })
        .collect()
}

fn object(key_hash: u32, kind: u8, value: &[u8]) -> PropEntry {
    let mut body = Vec::new();
    body.extend_from_slice(&1u16.to_le_bytes());
    body.extend_from_slice(&0xAAAA_AAAAu32.to_le_bytes());
    body.push(kind);
    body.extend_from_slice(value);
    PropEntry {
        class_hash: 0x3000,
        key_hash,
        body,
    }
}

fn bin(path: &str, links: &[&str], files: &[&str], filler: usize) -> ModEntry {
    let mut entries: Vec<PropEntry> = files
        .iter()
        .zip(1u32..)
        .map(|(file, key)| object(key, 18, &wad_path_hash(file).to_le_bytes()))
        .collect();
    if filler > 0 {
        let noise = text(filler, 5);
        let mut value = u16::try_from(noise.len())
            .expect("len")
            .to_le_bytes()
            .to_vec();
        value.extend_from_slice(&noise);
        entries.push(object(0x900, 16, &value));
    }
    let payload = serialize_prop_file(&PropFile {
        version: 3,
        links: links.iter().map(|link| (*link).to_owned()).collect(),
        entries,
    })
    .expect("serialize");
    entry(path, &payload)
}

fn planned(hosts: &HostIndex, entries: &mut [ModEntry]) -> BorrowPass {
    let first = plan::compute(hosts, entries, &AtomicBool::new(false)).expect("plan");
    run(hosts, entries, first).expect("borrow pass")
}

const SKIN: &str = "data/characters/ahri/skins/skin1.bin";
const SKIN0: &str = "data/characters/ahri/skins/skin0.bin";
const ANIMATIONS: &str = "data/characters/ahri/animations/skin1.bin";
const VFX: &str = "data/characters/ahri/vfx.bin";
const ASSET: &str = "assets/characters/ahri/skins/skin01/a.anm";

#[test]
fn a_second_stage_bin_placed_in_its_own_slot_keeps_its_files() {
    let mut slots = donors(1, 4_096, 8_192);
    slots.push(slot(AHRI, SKIN, 0x100, 30_000, 65_536));
    slots.push(slot(AHRI, ANIMATIONS, 0x200, 60_000, 65_536));
    let hosts = hosts(slots);
    let mut entries = [
        bin(SKIN, &[ANIMATIONS], &[], 0),
        bin(ANIMATIONS, &[], &[ASSET], 60_000),
        entry(ASSET, &text(2_000, 3)),
    ];
    entries[1].checksum = 2;
    let blocked = HashSet::from([(PathBuf::from(AHRI), 0x200u64)]);
    let mut first = plan::compute(&hosts, &entries, &AtomicBool::new(false)).expect("plan");
    first
        .placements
        .retain(|p| !blocked.contains(&(p.wad_path.clone(), p.data_offset)));
    first.used.retain(|key| !blocked.contains(key));
    first.placed_entries.remove(&entries[1].hash);
    first.overflow.push(1);

    let pass = run(&hosts, &mut entries, first).expect("borrow pass");
    assert_eq!(pass.dropped, Vec::<u64>::new());
    assert!(pass.redirects.contains_key(&wad_path_hash(ASSET)));
    assert!(
        pass.plan
            .placed_entries
            .contains(&wad_path_hash(ANIMATIONS))
    );
}

#[test]
fn a_file_of_the_base_skin_gets_the_slot_before_the_bin_of_another_skin() {
    let mut slots = donors(1, 80_000, 262_144);
    slots.push(slot(AHRI, SKIN0, 0x100, 30_000, 65_536));
    slots.push(slot(AHRI, SKIN, 0x200, 400, 1_000));
    let hosts = hosts(slots);
    let mut entries = [
        bin(SKIN0, &[], &[ASSET], 0),
        bin(SKIN, &[], &[ASSET], 50_000),
        entry(ASSET, &text(90_000, 3)),
    ];
    let pass = planned(&hosts, &mut entries);
    assert!(pass.redirects.contains_key(&wad_path_hash(ASSET)));
    assert!(!pass.plan.placed_entries.contains(&wad_path_hash(SKIN)));

    let mut alone = [bin(SKIN0, &[], &[], 0), bin(SKIN, &[], &[], 50_000)];
    let pass = planned(&hosts, &mut alone);
    assert!(pass.plan.placed_entries.contains(&wad_path_hash(SKIN)));
}

#[test]
fn bins_that_link_each_other_are_hosted_children_first() {
    let mut slots = donors(3, 60_000, 262_144);
    slots.push(slot(AHRI, SKIN, 0x100, 30_000, 65_536));
    let hosts = hosts(slots);
    let mut entries = [
        bin(SKIN, &[ANIMATIONS], &[], 0),
        bin(ANIMATIONS, &[VFX], &[], 0),
        bin(VFX, &[], &[ASSET], 0),
        entry(ASSET, &text(60_000, 3)),
    ];
    let pass = planned(&hosts, &mut entries);
    assert_eq!(pass.redirects.len(), 3);
    assert_eq!(pass.dropped, Vec::<u64>::new());
    let donor_of = |path: &str| {
        let hash = wad_path_hash(path);
        let target = pass.redirects[&hash].path_hash;
        hosts["global"]
            .iter()
            .find(|slot| slot.path_hash == target)
            .expect("donor")
            .data_offset
    };
    let hosted = pass
        .borrowed
        .iter()
        .find(|p| p.data_offset == donor_of(ANIMATIONS))
        .expect("animations BIN");
    let parsed =
        parse_prop_file(&zstd::decode_all(&hosted.chunk[..]).expect("decode")).expect("bin");
    assert_eq!(
        parsed.links.first().map(|link| wad_path_hash(link)),
        Some(pass.redirects[&wad_path_hash(VFX)].path_hash)
    );
}

#[test]
fn a_skin0_that_fits_nowhere_does_not_stop_the_other_entries() {
    let mut slots = donors(2, 4_096, 8_192);
    slots.push(slot(AHRI, SKIN0, 0x100, 2_000, 4_096));
    slots.push(slot(AHRI, SKIN, 0x200, 30_000, 65_536));
    let hosts = hosts(slots);
    let mut entries = [
        bin(SKIN0, &[], &[], 60_000),
        bin(SKIN, &[], &[ASSET], 0),
        entry(ASSET, &text(2_000, 3)),
    ];
    let pass = planned(&hosts, &mut entries);
    assert!(!pass.plan.placed_entries.contains(&wad_path_hash(SKIN0)));
    assert!(pass.plan.placed_entries.contains(&wad_path_hash(SKIN)));
    assert!(pass.redirects.contains_key(&wad_path_hash(ASSET)));
}

#[test]
fn a_file_no_bin_names_is_never_counted_as_placed() {
    let hosts = hosts(donors(1, 60_000, 262_144));
    let mut entries = [entry(ASSET, &text(2_000, 3))];
    let pass = planned(&hosts, &mut entries);
    assert!(pass.borrowed.is_empty());
    assert!(!pass.plan.placed_entries.contains(&wad_path_hash(ASSET)));
}

#[test]
fn a_file_with_its_own_slot_that_no_bin_names_takes_no_donor() {
    let mut slots = donors(1, 60_000, 262_144);
    slots.push(slot(AHRI, ASSET, 0x100, 1_000, 1_000));
    let hosts = hosts(slots);
    let mut entries = [entry(ASSET, &text(2_000, 3))];
    let pass = planned(&hosts, &mut entries);
    assert!(pass.borrowed.is_empty());
    assert_eq!(pass.dropped, Vec::<u64>::new());
    assert_eq!(pass.plan.overflow, vec![0]);
}

fn bank(id: u32, filler: usize) -> Vec<u8> {
    let mut bytes = b"BKHD".to_vec();
    bytes.extend_from_slice(&20u32.to_le_bytes());
    bytes.extend_from_slice(&145u32.to_le_bytes());
    bytes.extend_from_slice(&id.to_le_bytes());
    bytes.extend_from_slice(&[0u8; 12]);
    bytes.extend_from_slice(b"HIRC");
    bytes.extend_from_slice(&u32::try_from(filler).expect("len").to_le_bytes());
    bytes.extend_from_slice(&text(filler, 9));
    bytes
}

#[test]
fn a_bank_prefers_a_donor_in_an_archive_the_plan_already_writes() {
    let mine = "assets/sounds/wwise2016/sfx/characters/ahri/skins/skin01/new_sfx_events.bnk";
    let donor = |champion: &str| {
        format!(
            "assets/sounds/wwise2016/sfx/characters/{champion}/skins/skin05/{champion}_skin05_sfx_events.bnk"
        )
    };
    let hosts = hosts(vec![
        slot(AHRI, SKIN, 0x100, 30_000, 65_536),
        slot(AHRI, &donor("ahri"), 0x200, 40_000, 80_000),
        slot(XAYAH, &donor("xayah"), 0x300, 30_000, 60_000),
    ]);
    let mut entries = [bin(SKIN, &[], &[mine], 0), entry(mine, &bank(7, 9_000))];
    let pass = planned(&hosts, &mut entries);
    assert_eq!(pass.borrowed.len(), 1);
    assert_eq!(pass.borrowed[0].wad_path, PathBuf::from(AHRI));
}

#[test]
fn two_runs_write_the_same_bytes() {
    let plan_once = || {
        let mut slots = donors(6, 60_000, 262_144);
        for donor in donors(6, 60_000, 262_144) {
            slots.push(HostSlot {
                wad_path: PathBuf::from("UI.wad.client"),
                ..donor
            });
        }
        slots.push(slot(AHRI, SKIN, 0x100, 30_000, 65_536));
        let hosts = hosts(slots);
        let names: Vec<String> = (0..5).map(|i| format!("assets/{i}.anm")).collect();
        let files: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut entries = vec![bin(SKIN, &[], &files, 0)];
        entries.extend(
            files
                .iter()
                .zip(1..)
                .map(|(name, i)| entry(name, &text(20_000, i))),
        );
        let pass = planned(&hosts, &mut entries);
        pass.plan
            .placements
            .into_iter()
            .chain(pass.borrowed)
            .map(|p| (p.wad_path, p.data_offset, p.chunk))
            .collect::<Vec<_>>()
    };
    let first = plan_once();
    assert_eq!(first.len(), 6);
    for _ in 0..12 {
        assert!(plan_once() == first, "the same mod gave another plan");
    }
}

#[test]
fn a_bin_equal_to_the_game_is_rewritten_when_a_file_it_names_moves() {
    let skin = bin(SKIN, &[], &[ASSET], 0);
    let mut slots = donors(1, 60_000, 262_144);
    let mut held = slot(AHRI, SKIN, 0x100, 30_000, 65_536);
    held.spec.checksum = skin.checksum;
    slots.push(held);
    slots.push(slot(AHRI, ASSET, 0x200, 1_000, 1_000));
    let hosts = hosts(slots);
    let mut entries = [skin, entry(ASSET, &text(2_000, 3))];
    let pass = planned(&hosts, &mut entries);
    assert!(pass.redirects.contains_key(&wad_path_hash(ASSET)));
    assert_eq!(pass.dropped, Vec::<u64>::new());
    assert!(pass.plan.placements.iter().any(|p| p.data_offset == 0x100));
}

#[test]
fn a_file_whose_game_slot_is_shared_is_reported_as_lost() {
    let mut held = slot(AHRI, ASSET, 0x100, 1_000, 1_000);
    held.shared = true;
    let hosts = hosts(vec![held]);
    let mut entries = [entry(ASSET, &text(2_000, 3))];
    let pass = planned(&hosts, &mut entries);
    assert!(pass.unreferenced.is_empty());
    assert_eq!(pass.plan.overflow, vec![0]);
}

#[test]
fn a_file_the_host_index_does_not_list_is_looked_up_in_the_game_archive() {
    let archive =
        std::env::temp_dir().join(format!("bullet-held-{}.wad.client", std::process::id()));
    let mut writer = WadWriter::default();
    let stored = optimal_raw(b"a chunked texture".to_vec()).expect("raw");
    writer.insert(wad_path_hash(ASSET), stored);
    std::fs::write(&archive, writer.to_bytes().expect("wad")).expect("write");
    let in_archive = |path: &str| ModEntry {
        game_wad: Some(archive.clone()),
        ..entry(path, &text(2_000, 3))
    };
    let mut entries = [in_archive(ASSET), in_archive(VFX)];
    let pass = planned(&HostIndex::new(), &mut entries);
    std::fs::remove_file(&archive).expect("remove the test archive");
    assert_eq!(pass.plan.overflow, vec![0]);
    assert_eq!(pass.unreferenced, HashSet::from([wad_path_hash(VFX)]));
}

#[test]
fn a_file_named_only_by_a_bin_the_game_never_loads_takes_the_last_donor() {
    let idle = "data/characters/ahri/skins/skin77.bin";
    let idle_mesh = "assets/characters/ahri/skins/skin77/b.skl";
    let mut slots = donors(1, 60_000, 262_144);
    slots.push(slot(AHRI, SKIN, 0x100, 30_000, 65_536));
    let hosts = hosts(slots);
    let skeleton = [&[0u8, 0, 0, 0, 0xC3, 0x4F, 0xFD, 0x22][..], &text(2_000, 4)].concat();
    let mut entries = [
        bin(idle, &[], &[idle_mesh], 0),
        entry(idle_mesh, &skeleton),
        bin(SKIN, &[], &[ASSET], 0),
        entry(ASSET, &text(2_000, 3)),
    ];
    let pass = planned(&hosts, &mut entries);
    assert!(pass.redirects.contains_key(&wad_path_hash(ASSET)));
    assert!(!pass.redirects.contains_key(&wad_path_hash(idle_mesh)));
}
