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
fn a_map_without_its_own_donor_list_uses_the_rift_one() {
    for id in [12, 30, 453] {
        assert_eq!(donor_map(Some(id)), id);
    }
    for id in [None, Some(0), Some(11), Some(21), Some(22), Some(35)] {
        assert_eq!(donor_map(id), 11);
    }
}

#[test]
fn discovers_champion_and_map_bank_donors_excluding_referenced_ones() {
    let champ_used =
        "assets/sounds/wwise2016/sfx/characters/viego/skins/skin43/viego_skin43_sfx_events.bnk";
    let champ_free =
        "assets/sounds/wwise2016/sfx/characters/viego/skins/skin01/viego_skin01_sfx_events.bnk";
    let map_audio = MAP11_FEATURE_EVENTS_DONORS[0].replace("_events.bnk", "_audio.bnk");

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
                MAP11_FEATURE_EVENTS_DONORS[0],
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
    assert_eq!(donors[1].path, MAP11_FEATURE_EVENTS_DONORS[0]);
    assert_eq!(donors[1].tier, 2);
    assert_eq!(donors[2].path, map_audio);
    assert_eq!(donors[2].kind, BankKind::Audio);
}

#[test]
fn map11_never_borrows_map12_only_bank_donors_and_discovers_wpk_slots() {
    let map12_only = MAP12_FEATURE_EVENTS_DONORS[0];
    let map11_only = MAP11_FEATURE_EVENTS_DONORS[0];
    let ward_bank = WARD_SKIN_EVENTS_DONORS[0];
    let champ_wpk =
        "assets/sounds/wwise2016/vo/en_us/characters/jax/skins/skin01/jax_skin01_vo_audio.wpk";

    let mut hosts = HostIndex::new();
    hosts.insert(
        "jax.en_us".to_owned(),
        vec![slot(
            "Champions/Jax.en_US.wad.client",
            champ_wpk,
            CompressionType::Raw,
            6_000_000,
            1000,
        )],
    );
    hosts.insert(
        "map11".to_owned(),
        vec![
            slot(
                "Maps/Shipping/Map11.wad.client",
                ward_bank,
                CompressionType::Zstd,
                40_000,
                2000,
            ),
            slot(
                "Maps/Shipping/Map11.wad.client",
                map11_only,
                CompressionType::Zstd,
                114_000,
                3000,
            ),
        ],
    );
    hosts.insert(
        "map12".to_owned(),
        vec![slot(
            "Maps/Shipping/Map12.wad.client",
            map12_only,
            CompressionType::Zstd,
            97_000,
            4000,
        )],
    );

    let sr = discover_bank_donors_for_map(
        &hosts,
        Some(11),
        &HashSet::new(),
        &HashSet::new(),
        &HashSet::new(),
    );
    assert!(sr.iter().all(|d| d.path != map12_only));
    assert!(
        sr.iter()
            .any(|d| d.path == champ_wpk && d.kind == BankKind::Wpk && d.tier == 1)
    );
    assert!(sr.iter().any(|d| d.path == map11_only && d.tier == 2));
    assert!(sr.iter().any(|d| d.path == ward_bank && d.tier == 3));

    let aram = discover_bank_donors_for_map(
        &hosts,
        Some(12),
        &HashSet::new(),
        &HashSet::new(),
        &HashSet::new(),
    );
    assert!(aram.iter().any(|d| d.path == map12_only && d.tier == 2));
    assert!(aram.iter().all(|d| d.path != map11_only));
}

#[test]
fn classic_rift_lends_the_bank_its_own_map_loads_only_after_every_other() {
    let jade = MAP12_FEATURE_EVENTS_DONORS[0];
    let ward = WARD_SKIN_EVENTS_DONORS[0];
    let lender = "Maps/Shipping/Map453.wad.client";
    let mut hosts = HostIndex::new();
    hosts.insert(
        "map453".to_owned(),
        vec![
            slot(lender, jade, CompressionType::Zstd, 97_000, 1000),
            slot(
                lender,
                &jade.replace("_events.bnk", "_audio.bnk"),
                CompressionType::Raw,
                900_000,
                2000,
            ),
            slot(lender, ward, CompressionType::Zstd, 40_000, 3000),
        ],
    );

    let donors = discover_bank_donors_for_map(
        &hosts,
        Some(453),
        &HashSet::new(),
        &HashSet::new(),
        &HashSet::new(),
    );

    let last = donors.last().expect("donors");
    assert_eq!(donors[0].path, ward);
    assert!(last.path.contains("mode_jade_sfx") && last.tier > donors[0].tier);
}
