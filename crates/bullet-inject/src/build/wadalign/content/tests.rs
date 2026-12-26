use super::*;
use bullet_wad::wad::CompressionType;

fn entry(path: &str, hash: u64, size: usize) -> ModEntry {
    ModEntry {
        path: path.to_string(),
        hash,
        game_wad: None,
        data: Vec::new(),
        compression: CompressionType::Raw,
        uncompressed_size: size,
        checksum: 0,
    }
}

#[test]
fn paths_are_classified_by_what_the_player_sees_or_hears() {
    let cases = [
        ("data/characters/ahri/skins/skin1.bin", Kind::SkinBin),
        ("DATA\\Characters\\Ahri\\Skins\\Skin0.bin", Kind::SkinBin),
        ("data/characters/ahri/animations/skin1.bin", Kind::OtherBin),
        (
            "assets/characters/ahri/skins/skin01/ahri_skin01.skn",
            Kind::Mesh,
        ),
        ("assets/characters/ahri/skins/skin01/orb.scb", Kind::Mesh),
        (
            "assets/characters/ahri/skins/skin01/ahri_skin01.skl",
            Kind::Skeleton,
        ),
        (
            "assets/characters/ahri/skins/skin01/animations/idle.anm",
            Kind::Animation,
        ),
        (
            "assets/characters/ahri/skins/skin01/ahri_skin01_tx_cm.tex",
            Kind::Texture,
        ),
        (
            "assets/characters/ahri/skins/skin01/loadscreen.dds",
            Kind::Texture,
        ),
        (
            "assets/characters/ahri/skins/skin01/particles/orb_glow.tex",
            Kind::Vfx,
        ),
        (
            "assets/characters/ahri/skins/skin01/particles/orb_mesh.scb",
            Kind::Vfx,
        ),
        (
            "assets/sounds/wwise2016/sfx/characters/ahri/skins/skin01/ahri_skin01_sfx_audio.bnk",
            Kind::SfxAudio,
        ),
        (
            "assets/sounds/wwise2016/sfx/characters/ahri/skins/skin01/ahri_skin01_sfx_audio.wpk",
            Kind::SfxAudio,
        ),
        (
            "assets/sounds/wwise2016/sfx/characters/ahri/skins/skin01/ahri_skin01_sfx_events.bnk",
            Kind::SfxEvents,
        ),
        (
            "assets/sounds/wwise2016/vo/en_us/characters/ahri/skins/skin01/ahri_skin01_vo_events.bnk",
            Kind::VoEvents,
        ),
        (
            "assets/sounds/wwise2016/vo/characters/ahri/skins/skin01/ahri_skin01_vo_basetag_events.bnk",
            Kind::VoEvents,
        ),
        (
            "assets/sounds/wwise2016/vo/en_us/characters/ahri/skins/skin01/ahri_skin01_vo_audio.wpk",
            Kind::VoAudio,
        ),
        ("data/menu/en_us/lol.stringtable", Kind::StringTable),
        ("data/menu/fontconfig_en_us.txt", Kind::StringTable),
        ("data/characters/ahri/ahri.txt", Kind::Other),
        ("", Kind::Unnamed),
    ];
    for (path, kind) in cases {
        assert_eq!(Kind::of(path), kind, "{path}");
    }
}

#[test]
fn the_cap_keeps_the_first_items_and_counts_all() {
    let (shown, total) = capped(0..25, KEPT_CAP);
    assert_eq!(shown, (0..20).collect::<Vec<_>>());
    assert_eq!(total, 25);
    let (shown, total) = capped(0..3, KEPT_CAP);
    assert_eq!(shown, vec![0, 1, 2]);
    assert_eq!(total, 3);
}

#[test]
fn the_report_counts_kinds_and_names_every_kept_entry_with_its_reason() {
    let entries = vec![
        entry("data/characters/ahri/skins/skin1.bin", 1, 100),
        entry("assets/characters/ahri/skins/skin01/a.skn", 2, 4000),
        entry("assets/characters/ahri/skins/skin01/a.tex", 3, 9000),
        entry("assets/sounds/wwise2016/sfx/a_sfx_audio.bnk", 4, 500),
        entry("", 0x55, 10),
    ];
    let placed: HashSet<u64> = [1, 2].into_iter().collect();
    let report = report(
        &entries,
        &placed,
        &[2],
        &[4],
        &HashMap::new(),
        &HashSet::new(),
    );
    assert_eq!(
        report.summary,
        "skin_bin 1/1 100 B, mesh 1/1 4000 B, texture 0/1 9000 B, sfx_audio 0/1 500 B, unnamed 0/1 10 B"
    );
    assert_eq!(report.kept_total, 3);
    assert_eq!(report.kept_bytes, 9510);
    assert_eq!(
        report.kept,
        vec![
            "assets/characters/ahri/skins/skin01/a.tex [texture] 9000 B: no host slot large enough"
                .to_string(),
            "assets/sounds/wwise2016/sfx/a_sfx_audio.bnk [sfx_audio] 500 B: borrowed slot dropped, no placed BIN points at it"
                .to_string(),
            "0000000000000055 [unnamed] 10 B: no slot took it".to_string(),
        ]
    );
}

#[test]
fn an_empty_plan_reports_none() {
    let report = report(
        &[],
        &HashSet::new(),
        &[],
        &[],
        &HashMap::new(),
        &HashSet::new(),
    );
    assert_eq!(report.summary, "none");
    assert_eq!(report.kept_total, 0);
}

#[test]
fn the_kept_list_shows_the_twenty_largest_and_counts_every_kept_entry() {
    let entries: Vec<ModEntry> = (1..=25u64)
        .map(|i| {
            entry(
                &format!("assets/characters/ahri/skins/skin01/t{i}.tex"),
                i,
                usize::try_from(i).unwrap_or(0) * 100,
            )
        })
        .collect();
    let report = report(
        &entries,
        &HashSet::new(),
        &[],
        &[],
        &HashMap::new(),
        &HashSet::new(),
    );
    assert_eq!(report.kept_total, 25);
    assert_eq!(report.kept.len(), KEPT_CAP);
    assert_eq!(report.kept_bytes, (1..=25u64).map(|i| i * 100).sum::<u64>());
    assert!(report.kept[0].contains("t25.tex [texture] 2500 B"));
    assert!(report.kept[19].contains("t6.tex [texture] 600 B"));
    assert_eq!(report.summary, "texture 0/25 32500 B");
}

#[test]
fn vo_locales_name_each_voice_locale_and_none_for_unlocalized_voice_banks() {
    assert_eq!(vo_locales(["data/characters/ahri/skins/skin1.bin"]), "none");
    assert_eq!(
        vo_locales([
            "assets/sounds/wwise2016/vo/en_us/characters/ahri/skins/skin01/ahri_skin01_vo_events.bnk",
            "assets/sounds/wwise2016/vo/pt_br/characters/ahri/skins/skin01/ahri_skin01_vo_audio.wpk",
            "assets/sounds/wwise2016/vo/characters/ahri/skins/skin01/ahri_skin01_vo_basetag_events.bnk",
            "assets/sounds/wwise2016/sfx/characters/ahri/skins/skin01/ahri_skin01_sfx_events.bnk",
        ]),
        "en_us,none,pt_br"
    );
}

#[test]
fn an_unreferenced_file_is_counted_apart_and_a_full_pool_is_named_as_the_reason() {
    let entries = vec![
        entry("assets/characters/ahri/skins/skin01/a.tex", 1, 100),
        entry("assets/characters/ahri/skins/skin01/b.tex", 2, 200),
    ];
    let report = report(
        &entries,
        &HashSet::new(),
        &[1],
        &[],
        &HashMap::from([(2, Refusal::PoolFull)]),
        &HashSet::from([1]),
    );
    assert_eq!(report.unreferenced, 1);
    assert_eq!(
        report.kept,
        vec![
            "assets/characters/ahri/skins/skin01/b.tex [texture] 200 B: every donor slot that fits it is taken"
                .to_string()
        ]
    );
}

#[test]
fn a_file_mounted_in_many_archives_is_reported_once() {
    let entries: Vec<ModEntry> = (0..3)
        .map(|_| entry("assets/characters/zed/item_metadata.rec", 9, 2059))
        .collect();
    let unplaced = report_unplaced(&entries, &[0, 1, 2], &HashSet::new());
    let content = report(
        &entries,
        &HashSet::new(),
        &[0, 1, 2],
        &[],
        &HashMap::new(),
        &HashSet::new(),
    );
    assert_eq!(unplaced.len(), 1);
    assert_eq!(content.kept_total, 1);
}
