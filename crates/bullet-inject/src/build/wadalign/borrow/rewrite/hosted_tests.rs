use super::super::super::donors::{UNLOADED_DONOR_PATHS, unloaded_donors};
use super::*;
use bullet_wad::align::SlotSpec;
use xxhash_rust::xxh3::xxh3_64;

const RECORD_PATH: &str = "data/characters/jinxmine/skins/skin0.bin";
const CHECKSUM: u64 = 0x5151_5151_5151_5151;

fn slot(wad: &str, path: &str, csz: usize, usz: usize) -> HostSlot {
    HostSlot {
        wad_path: PathBuf::from(wad),
        path_hash: wad_path_hash(path),
        data_offset: 0x4000,
        spec: SlotSpec {
            csz,
            usz,
            checksum: CHECKSUM,
            kind: CompressionType::Zstd,
        },
        shared: false,
    }
}

fn record() -> PropFile {
    let object = |key_hash: u32, text_len: u16| {
        let mut body = Vec::new();
        body.extend_from_slice(&1u16.to_le_bytes());
        body.extend_from_slice(&0xDDDD_DDDDu32.to_le_bytes());
        body.push(16);
        body.extend_from_slice(&text_len.to_le_bytes());
        let mut state = key_hash;
        body.extend((0..text_len).map(|_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            b'a' + (state >> 24) as u8 % 26
        }));
        PropEntry {
            class_hash: 0x9B67_E9F6,
            key_hash,
            body,
        }
    };
    PropFile {
        version: 3,
        links: vec!["DATA/Characters/JinxMine/JinxMine.bin".to_owned()],
        entries: vec![object(0x7862_8AEF, 250), object(0x5337_9265, 20)],
    }
}

fn mine_entry(file: &PropFile) -> ModEntry {
    let payload = serialize_prop_file(file).expect("serialize");
    ModEntry {
        path: RECORD_PATH.to_owned(),
        hash: wad_path_hash(RECORD_PATH),
        game_wad: Some(PathBuf::from("Champions/Jinx.wad.client")),
        data: zstd::bulk::compress(&payload, 3).expect("zstd"),
        compression: CompressionType::Zstd,
        uncompressed_size: payload.len(),
        checksum: 0,
    }
}

fn hosts_with(donors: Vec<HostSlot>, csz: usize, usz: usize) -> HostIndex {
    HostIndex::from([
        ("Global".to_owned(), donors),
        (
            "Champions".to_owned(),
            vec![slot("Champions/Jinx.wad.client", RECORD_PATH, csz, usz)],
        ),
    ])
}

fn pool_of(hosts: &HostIndex) -> CandidatePool {
    CandidatePool::from_index(hosts, &HashMap::new(), &unloaded_donors())
}

fn decoded(placement: &Placement) -> PropFile {
    let bin = zstd::stream::decode_all(placement.chunk.as_slice()).expect("chunk");
    parse_prop_file(&bin).expect("PROP")
}

#[test]
fn a_record_in_a_slot_of_262_bytes_is_linked_from_a_donor() {
    let file = record();
    let entry = mine_entry(&file);
    let lends = |path: &&&str| path.len() <= 110 && !path.ends_with(".scb");
    for donor in UNLOADED_DONOR_PATHS.iter().filter(lends) {
        for (csz, usz) in [(262, 365), (268, 465), (271, 470)] {
            let donors = vec![slot("Global.wad.client", donor, 32_768, 262_144)];
            let hosts = hosts_with(donors, csz, usz);
            let hosted = BinHoster::new(&hosts, &AtomicBool::new(false))
                .host(&mut pool_of(&hosts), &entry, &HashSet::new())
                .unwrap_or_else(|| panic!("{donor} from a slot of {csz} bytes"));

            let chunk = &hosted.own[0].chunk;
            assert_eq!((chunk.len(), xxh3_64(chunk)), (csz, CHECKSUM));
            let own = decoded(&hosted.own[0]);
            assert_eq!(own.links, vec![(*donor).to_owned()]);

            let part = decoded(&hosted.parts[0]);
            assert_eq!(part.links, file.links);
            for object in &file.entries {
                let homes: Vec<&PropEntry> = [&own, &part]
                    .iter()
                    .flat_map(|bin| &bin.entries)
                    .filter(|other| other.key_hash == object.key_hash)
                    .collect();
                assert_eq!(homes.len(), 1, "each object lives in one BIN");
                assert_eq!(homes[0].body, object.body);
            }
        }
    }
}

#[test]
fn a_donor_with_a_path_too_long_for_the_slot_gives_way_to_the_next() {
    let longest = UNLOADED_DONOR_PATHS
        .into_iter()
        .max_by_key(|path| path.len())
        .expect("donors");
    let donors = vec![
        slot("Global.wad.client", longest, 32_768, 131_072),
        slot(
            "Global.wad.client",
            UNLOADED_DONOR_PATHS[0],
            32_768,
            262_144,
        ),
    ];
    let hosts = hosts_with(donors, 262, 365);
    let mut pool = pool_of(&hosts);
    let hosted = BinHoster::new(&hosts, &AtomicBool::new(false))
        .host(&mut pool, &mine_entry(&record()), &HashSet::new())
        .expect("the second donor has a path that fits");
    assert_eq!(
        decoded(&hosted.own[0]).links,
        vec![UNLOADED_DONOR_PATHS[0].to_owned()]
    );
    assert_eq!(pool.len(), 1, "the refused donor goes back to the pool");
}
