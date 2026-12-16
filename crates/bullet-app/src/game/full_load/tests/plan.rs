use crate::full_load::plan::{Listing, PlanInput, TocError, plan, toc_prefix_len};
use crate::full_load::policy::MIB;

fn listing() -> Listing {
    Listing::from_files(
        [
            ("League of Legends.exe", 42),
            ("d3dcompiler_47.dll", 4),
            ("readme.txt", 1),
            ("DATA/FINAL/Global.wad.client", 987),
            ("DATA/FINAL/UI.wad.client", 431),
            ("DATA/FINAL/UI.en_US.wad.client", 1),
            ("DATA/FINAL/UI.pt_BR.wad.client", 1),
            ("DATA/FINAL/Bootstrap.windows.wad.client", 50),
            ("DATA/FINAL/DATA.wad.client", 54),
            ("DATA/FINAL/ShaderCache.dx11.wad.client", 47),
            ("DATA/FINAL/Scripts.wad.client", 6),
            ("DATA/FINAL/Companions.wad.client", 1_150),
            ("DATA/FINAL/TFTCommon.wad.client", 10),
            ("DATA/FINAL/Shaders/Shaders.wad.client", 33),
            ("DATA/FINAL/Localized/Global.en_US.wad.client", 4),
            ("DATA/FINAL/Localized/Global.pt_BR.wad.client", 4),
            ("DATA/FINAL/Maps/Shipping/Common.wad.client", 104),
            ("DATA/FINAL/Maps/Shipping/Common.en_US.wad.client", 1),
            ("DATA/FINAL/Maps/Shipping/Map11.wad.client", 2_390),
            ("DATA/FINAL/Maps/Shipping/Map11.en_US.wad.client", 58),
            ("DATA/FINAL/Maps/Shipping/Map12.wad.client", 700),
            ("DATA/FINAL/Maps/Shipping/Map22.wad.client", 300),
            ("DATA/FINAL/Maps/Shipping/Map30.wad.client", 400),
            ("DATA/FINAL/Champions/Ahri.wad.client", 90),
            ("DATA/FINAL/Champions/Ahri.en_US.wad.client", 3),
            ("DATA/FINAL/Champions/Ahri.pt_BR.wad.client", 3),
            ("DATA/FINAL/Champions/Aatrox.wad.client", 95),
            ("DATA/FINAL/Champions/Lux.wad.client", 120),
            ("DATA/FINAL/Champions/Yasuo.wad.client", 99),
        ]
        .map(|(rel, mib)| (rel.to_owned(), mib * MIB)),
    )
}

fn names(map_id: u32, locale: Option<&str>, champions: &[String]) -> Vec<(String, bool)> {
    plan(
        &listing(),
        &PlanInput {
            map_id,
            locale,
            champions,
        },
    )
    .into_iter()
    .map(|entry| (entry.rel, entry.toc_only))
    .collect()
}

fn whole(rel: &str) -> (String, bool) {
    (rel.to_owned(), false)
}

fn toc(rel: &str) -> (String, bool) {
    (rel.to_owned(), true)
}

#[test]
fn summoners_rift_reads_the_map_first_then_shared_wads_tocs_champions_and_boot_files() {
    let champions = ["ahri".to_owned(), "Lux".to_owned()];
    let planned = names(11, Some("en_US"), &champions);
    let expected = vec![
        whole("DATA/FINAL/Maps/Shipping/Map11.wad.client"),
        whole("DATA/FINAL/Maps/Shipping/Map11.en_US.wad.client"),
        whole("DATA/FINAL/Maps/Shipping/Common.wad.client"),
        whole("DATA/FINAL/Maps/Shipping/Common.en_US.wad.client"),
        whole("DATA/FINAL/Global.wad.client"),
        whole("DATA/FINAL/Localized/Global.en_US.wad.client"),
        whole("DATA/FINAL/UI.wad.client"),
        whole("DATA/FINAL/UI.en_US.wad.client"),
        toc("DATA/FINAL/Global.wad.client"),
        toc("DATA/FINAL/UI.wad.client"),
        toc("DATA/FINAL/Bootstrap.windows.wad.client"),
        toc("DATA/FINAL/Maps/Shipping/Map11.wad.client"),
        toc("DATA/FINAL/Maps/Shipping/Map12.wad.client"),
        toc("DATA/FINAL/Maps/Shipping/Map30.wad.client"),
        whole("DATA/FINAL/Champions/Ahri.wad.client"),
        whole("DATA/FINAL/Champions/Ahri.en_US.wad.client"),
        whole("DATA/FINAL/Champions/Lux.wad.client"),
        whole("League of Legends.exe"),
        whole("d3dcompiler_47.dll"),
        whole("DATA/FINAL/Bootstrap.windows.wad.client"),
        whole("DATA/FINAL/DATA.wad.client"),
        whole("DATA/FINAL/ShaderCache.dx11.wad.client"),
        whole("DATA/FINAL/Shaders/Shaders.wad.client"),
        whole("DATA/FINAL/Scripts.wad.client"),
    ];
    assert_eq!(planned, expected);
}

#[test]
fn aram_starts_with_its_own_map_and_tft_adds_its_set() {
    let aram = names(12, Some("en_US"), &[]);
    assert_eq!(aram[0], whole("DATA/FINAL/Maps/Shipping/Map12.wad.client"));
    assert!(!aram.contains(&whole("DATA/FINAL/Maps/Shipping/Map11.wad.client")));
    assert!(!aram.iter().any(|(rel, _)| rel.contains("Companions")));

    let tft = names(22, Some("en_US"), &[]);
    assert_eq!(tft[0], whole("DATA/FINAL/Maps/Shipping/Map22.wad.client"));
    let companions = tft
        .iter()
        .position(|e| *e == whole("DATA/FINAL/Companions.wad.client"))
        .expect("companions");
    let first_toc = tft.iter().position(|(_, toc)| *toc).expect("tocs");
    assert!(companions < first_toc);
    assert!(tft.contains(&whole("DATA/FINAL/TFTCommon.wad.client")));
}

#[test]
fn only_the_installed_locale_is_read_and_unknown_locale_reads_every_installed_one() {
    let pt = names(11, Some("pt_BR"), &["Ahri".to_owned()]);
    assert!(pt.contains(&whole("DATA/FINAL/UI.pt_BR.wad.client")));
    assert!(pt.contains(&whole("DATA/FINAL/Champions/Ahri.pt_BR.wad.client")));
    assert!(!pt.iter().any(|(rel, _)| rel.contains("en_US")));

    let any = names(11, None, &[]);
    assert!(any.contains(&whole("DATA/FINAL/UI.pt_BR.wad.client")));
    assert!(any.contains(&whole("DATA/FINAL/UI.en_US.wad.client")));
    assert!(!any.contains(&whole("readme.txt")));
}

#[test]
fn champions_keep_recency_order_stop_at_three_and_missing_files_are_skipped() {
    let champions = [
        "Yasuo".to_owned(),
        "Missing".to_owned(),
        "AATROX".to_owned(),
        "Ahri".to_owned(),
        "Lux".to_owned(),
    ];
    let picked: Vec<String> = names(11, Some("en_US"), &champions)
        .into_iter()
        .filter(|(rel, _)| rel.starts_with("DATA/FINAL/Champions/"))
        .map(|(rel, _)| rel)
        .collect();
    assert_eq!(
        picked,
        [
            "DATA/FINAL/Champions/Yasuo.wad.client",
            "DATA/FINAL/Champions/Aatrox.wad.client"
        ]
    );
}

#[test]
fn names_match_without_case_and_nothing_is_planned_twice() {
    let champions = ["ahri".to_owned(), "AHRI".to_owned()];
    let planned = names(11, Some("EN_us"), &champions);
    let mut seen = std::collections::HashSet::new();
    for entry in &planned {
        assert!(seen.insert(entry.clone()), "duplicate {entry:?}");
    }
    assert!(planned.contains(&whole("DATA/FINAL/Maps/Shipping/Map11.en_US.wad.client")));
    assert!(
        plan(
            &Listing::default(),
            &PlanInput {
                map_id: 11,
                locale: None,
                champions: &[],
            }
        )
        .is_empty()
    );
}

#[test]
fn the_toc_prefix_comes_from_the_wad_header() {
    let mut header = vec![0u8; 272];
    header[..4].copy_from_slice(&[b'R', b'W', 3, 4]);
    header[268..272].copy_from_slice(&1000u32.to_le_bytes());
    assert_eq!(toc_prefix_len(&header), Ok(272 + 32_000));
    assert_eq!(
        toc_prefix_len(&header[..100]),
        Err(TocError::Truncated(100))
    );
    header[2] = 2;
    assert_eq!(toc_prefix_len(&header), Err(TocError::NotWad));
}
