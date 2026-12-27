use super::super::mods_tests::{path_field, prop};
use super::super::tests::{TempDir, make_mod, write_wad};
use super::*;

const STRING: u8 = 16;
const BANK: &str =
    "ASSETS/Sounds/Wwise2016/VO/en_US/Characters/Jax/Skins/Base/Jax_Base_VO_audio.bnk";
const CHROMA: &str =
    "ASSETS/Sounds/Wwise2016/VO/en_US/Characters/Jax/Skins/Skin301/Jax_Skin301_VO_audio.bnk";

fn spoken(path: &str, language: &str) -> u64 {
    wad_path_hash(&path.replace("en_US", language))
}

fn naming(path: &str) -> Vec<u8> {
    prop(&[], vec![(0x9B67, vec![path_field(1, STRING, path)])])
}

fn game_speaking(root: &Path, languages: &[&str]) -> PathBuf {
    let game = root.join("Game");
    let champions = game.join("DATA/FINAL/Champions");
    write_wad(
        &champions.join("Jax.wad.client"),
        &[
            (1, b"jax model"),
            (
                wad_path_hash("data/characters/jax/skins/skin0.bin"),
                &naming(BANK),
            ),
            (77, &naming(CHROMA)),
        ],
    );
    for language in languages {
        write_wad(
            &champions.join(format!("Jax.{language}.wad.client")),
            &[
                (spoken(BANK, language), b"BKHD game voice"),
                (spoken(CHROMA, language), b"BKHD game chroma voice"),
            ],
        );
    }
    game
}

fn planned(game: &Path, mods: &Path) -> Vec<(String, u64, Vec<u8>)> {
    let entries = plan_entries(game, mods, &["jax_mod".into()], &AtomicBool::new(false));
    let mut out: Vec<_> = entries
        .expect("plan")
        .into_iter()
        .map(|e| {
            let wad = e.wad_relpath.file_name().expect("name").to_string_lossy();
            (wad.into_owned(), e.path_hash, e.decoded().expect("decoded"))
        })
        .collect();
    out.sort();
    out
}

#[test]
fn a_voice_wad_of_another_language_is_armed_in_the_installed_one() {
    let root = TempDir::new("voice_wad");
    let game = game_speaking(&root.0, &["pt_BR"]);
    let mods = root.0.join("mods");
    let jax = make_mod(&mods, "jax_mod").join("WAD");
    write_wad(&jax.join("Jax.wad.client"), &[(1, b"new model")]);
    write_wad(
        &jax.join("Jax.en_US.wad.client"),
        &[
            (spoken(BANK, "en_US"), b"BKHD new voice"),
            (spoken(CHROMA, "en_US"), b"BKHD new chroma voice"),
            (999, b"BKHD unknown"),
        ],
    );
    let mut expected = vec![
        (
            "Jax.pt_BR.wad.client".to_owned(),
            spoken(BANK, "pt_BR"),
            b"BKHD new voice".to_vec(),
        ),
        (
            "Jax.pt_BR.wad.client".to_owned(),
            spoken(CHROMA, "pt_BR"),
            b"BKHD new chroma voice".to_vec(),
        ),
        ("Jax.wad.client".to_owned(), 1, b"new model".to_vec()),
    ];
    expected.sort();
    assert_eq!(planned(&game, &mods), expected);
}

#[test]
fn voices_of_another_language_inside_the_champion_wad_are_armed_in_the_installed_one() {
    let root = TempDir::new("voice_inside");
    let game = game_speaking(&root.0, &["pt_BR", "ko_KR"]);
    let mods = root.0.join("mods");
    let jax = make_mod(&mods, "jax_mod").join("WAD/Jax.wad.client");
    write_wad(
        &jax,
        &[
            (1, b"new model"),
            (spoken(BANK, "en_US"), b"BKHD new voice"),
            (555, b"BKHD own sound"),
        ],
    );
    let planned = planned(&game, &mods);
    let listed: Vec<(&str, u64)> = planned.iter().map(|(w, h, _)| (w.as_str(), *h)).collect();
    assert_eq!(
        listed,
        vec![
            ("Jax.ko_KR.wad.client", spoken(BANK, "ko_KR")),
            ("Jax.pt_BR.wad.client", spoken(BANK, "pt_BR")),
            ("Jax.wad.client", 1),
            ("Jax.wad.client", 555),
        ],
        "every installed language takes the voice; a sound nobody names stays an extra file"
    );
}

#[test]
fn a_folder_mod_moves_a_voice_by_its_own_path_and_leaves_out_what_the_game_does_not_have() {
    let root = TempDir::new("voice_folder");
    let game = game_speaking(&root.0, &["pt_BR"]);
    let mods = root.0.join("mods");
    let jax = make_mod(&mods, "jax_mod").join("WAD/Jax.wad.client");
    let own = "ASSETS/Sounds/Wwise2016/VO/en_US/Characters/Jax/own_audio.bnk";
    for (path, bytes) in [
        (BANK, b"BKHD new voice".as_slice()),
        (own, b"BKHD own voice"),
        ("ASSETS/own.txt", b"text"),
    ] {
        let file = jax.join(path);
        std::fs::create_dir_all(file.parent().expect("parent")).expect("dir");
        std::fs::write(file, bytes).expect("file");
    }
    let planned = planned(&game, &mods);
    let listed: Vec<(&str, u64)> = planned.iter().map(|(w, h, _)| (w.as_str(), *h)).collect();
    assert_eq!(
        listed,
        vec![
            ("Jax.pt_BR.wad.client", spoken(BANK, "pt_BR")),
            ("Jax.wad.client", wad_path_hash("ASSETS/own.txt")),
        ]
    );
}

#[test]
fn a_voice_mod_of_the_installed_language_is_planned_as_it_is() {
    let root = TempDir::new("voice_same");
    let game = game_speaking(&root.0, &["en_US"]);
    let mods = root.0.join("mods");
    let jax = make_mod(&mods, "jax_mod").join("WAD");
    let own = "ASSETS/Sounds/Wwise2016/VO/en_US/Characters/Jax/own_audio.bnk";
    write_wad(
        &jax.join("Jax.wad.client"),
        &[(wad_path_hash(own), b"BKHD own voice"), (88, &naming(own))],
    );
    write_wad(
        &jax.join("Jax.en_US.wad.client"),
        &[(spoken(BANK, "en_US"), b"BKHD new voice")],
    );
    let planned = planned(&game, &mods);
    let mut listed: Vec<(&str, u64)> = planned.iter().map(|(w, h, _)| (w.as_str(), *h)).collect();
    listed.sort_unstable();
    let mut expected = vec![
        ("Jax.en_US.wad.client", spoken(BANK, "en_US")),
        ("Jax.wad.client", 88),
        ("Jax.wad.client", wad_path_hash(own)),
    ];
    expected.sort_unstable();
    assert_eq!(listed, expected);
}

#[test]
fn a_bank_without_a_language_in_its_path_is_not_looked_for_in_every_skin() {
    let root = TempDir::new("voice_none");
    let game = game_speaking(&root.0, &["pt_BR"]);
    let mods = root.0.join("mods");
    let jax = make_mod(&mods, "jax_mod").join("WAD/Jax.wad.client");
    let generated = "ASSETS/Sounds/Wwise2016/VO/Characters/Jax/Jax_basetag_events.bnk";
    for path in [generated, BANK] {
        let file = jax.join(path);
        std::fs::create_dir_all(file.parent().expect("parent")).expect("dir");
        std::fs::write(file, b"BKHD events").expect("file");
    }
    let game = get_or_index_game(&game).expect("game");
    let index = index_mod(&mods.join("jax_mod"), "jax_mod").expect("mod");
    let search = Search::new(&game, &index, "jax").expect("search");
    assert_eq!(search.pending, BTreeSet::from([wad_path_hash(BANK)]));
}

#[test]
fn a_folder_mod_keeps_its_own_voice_files_of_the_installed_language() {
    for language in ["pt_BR", "zh_CN"] {
        let root = TempDir::new("voice_own_language");
        let game = game_speaking(&root.0, &[language]);
        let mods = root.0.join("mods");
        let jax = make_mod(&mods, "jax_mod").join("WAD/Jax.wad.client");
        let own = format!("ASSETS/Sounds/Wwise2016/VO/{language}/Characters/Jax/own_audio.bnk");
        let bank = BANK.replace("en_US", language);
        for path in [&own, &bank] {
            let file = jax.join(path);
            std::fs::create_dir_all(file.parent().expect("parent")).expect("dir");
            std::fs::write(file, b"BKHD own voice").expect("file");
        }
        let planned = planned(&game, &mods);
        let mut listed: Vec<(&str, u64)> =
            planned.iter().map(|(w, h, _)| (w.as_str(), *h)).collect();
        listed.sort_by_key(|(wad, hash)| (*wad == "Jax.wad.client", *hash != wad_path_hash(&bank)));
        assert_eq!(
            listed,
            vec![
                (
                    format!("Jax.{language}.wad.client").as_str(),
                    wad_path_hash(&bank)
                ),
                ("Jax.wad.client", wad_path_hash(&bank)),
                ("Jax.wad.client", wad_path_hash(&own)),
            ],
            "{language}"
        );
    }
}
