use super::*;
use bullet_wad::align::SlotSpec;

fn slot(wad: &str, path: &str, kind: CompressionType, size: usize, offset: u64) -> HostSlot {
    HostSlot {
        wad_path: PathBuf::from(wad),
        path_hash: wad_path_hash(path),
        data_offset: offset,
        spec: SlotSpec {
            csz: size,
            usz: size,
            checksum: 0x1234,
            kind,
        },
        shared: false,
    }
}

#[test]
fn bank_kind_classifies_events_audio_and_other() {
    assert_eq!(bank_kind("Foo_SFX_events.bnk"), BankKind::Events);
    assert_eq!(bank_kind("Foo_SFX_audio.bnk"), BankKind::Audio);
    assert_eq!(bank_kind("Foo.bnk"), BankKind::Other);
}

#[test]
fn discovers_champion_and_map_bank_donors_excluding_referenced_ones() {
    let champ_used =
        "assets/sounds/wwise2016/sfx/characters/viego/skins/skin43/viego_skin43_sfx_events.bnk";
    let champ_free =
        "assets/sounds/wwise2016/sfx/characters/viego/skins/skin01/viego_skin01_sfx_events.bnk";
    let map_audio = MAP11_EVENTS_DONORS[0].replace("_events.bnk", "_audio.bnk");

    let mut hosts = HostIndex::new();
    hosts.insert(
        "viego".to_owned(),
        vec![
            slot(
                "Champions/Viego.wad.client",
                champ_used,
                CompressionType::Zstd,
                80_000,
                1000,
            ),
            slot(
                "Champions/Viego.wad.client",
                champ_free,
                CompressionType::Zstd,
                90_000,
                2000,
            ),
        ],
    );
    hosts.insert(
        "map11".to_owned(),
        vec![
            slot(
                "Maps/Shipping/Map11.wad.client",
                MAP11_EVENTS_DONORS[0],
                CompressionType::Zstd,
                120_000,
                3000,
            ),
            slot(
                "Maps/Shipping/Map11.wad.client",
                &map_audio,
                CompressionType::Raw,
                500_000,
                4000,
            ),
        ],
    );

    let referenced = HashSet::from([champ_used.to_owned()]);
    let donors = discover_bank_donors(&hosts, &referenced, &HashSet::new(), &HashSet::new());
    assert_eq!(donors.len(), 3);
    assert_eq!(donors[0].path, champ_free);
    assert_eq!(donors[0].tier, 1);
    assert_eq!(donors[1].path, MAP11_EVENTS_DONORS[0]);
    assert_eq!(donors[1].tier, 2);
    assert_eq!(donors[2].path, map_audio);
    assert_eq!(donors[2].kind, BankKind::Audio);
}
