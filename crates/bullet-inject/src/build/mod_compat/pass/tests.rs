use super::super::tests::*;
use super::*;

const SKIN0: &str = "data/characters/zed/skins/skin0.bin";

fn naming(links: &[String], assets: &[&str]) -> Vec<u8> {
    let fields: Vec<_> = (1..)
        .zip(assets)
        .map(|(name, text)| string_field(name, text))
        .collect();
    serialize_prop_file(&bullet_wad::prop::PropFile {
        version: 3,
        links: links.to_vec(),
        entries: vec![bullet_wad::prop::PropEntry {
            class_hash: 0x1111,
            key_hash: 0x2222,
            body: write_fields(&fields).expect("fields"),
        }],
    })
    .expect("prop")
}

fn patch(prop: &[u8]) -> Vec<u8> {
    [
        b"PTCH".as_slice(),
        &1u32.to_le_bytes(),
        &0u32.to_le_bytes(),
        prop,
    ]
    .concat()
}

#[test]
fn one_pass_repairs_links_and_assets_and_names_what_resolves_nowhere() {
    let dir = temp("one_pass");
    let current = shared(&[0, 1, 44], false);
    let game = game_with(&dir, std::slice::from_ref(&current));
    let mut hashes = game_hash_set(&game);
    hashes.insert(wad_path_hash("ASSETS/Zed/Glow.tex"));
    let wad = dir.join("mod").join("WAD").join("Zed.wad.client");
    write_wad(
        &wad,
        &[
            (
                wad_path_hash(SKIN0),
                naming(
                    &[shared(&[0, 1], false)],
                    &[
                        "ASSETS/Zed/Glow.dds",
                        "ASSETS/Zed/Gone.tex",
                        "ASSETS/Zed/Own.tex",
                    ],
                ),
            ),
            (wad_path_hash("ASSETS/Zed/Own.tex"), b"TEX\0".to_vec()),
            (
                7,
                patch(&naming(
                    &[],
                    &["ASSETS/Zed/Glow.dds", "ASSETS/VO/pt_BR/Zed_audio.bnk"],
                )),
            ),
            (8, b"PTCH damaged".to_vec()),
        ],
    );

    let own = mod_hashes(std::slice::from_ref(&wad));
    let checked = Repairer::new(&game, &hashes)
        .check_and_repair(&wad, &own)
        .expect("pass");

    let repair = checked.repair.expect("repair");
    assert_eq!(repair.relinks.len(), 3, "{:?}", repair.relinks);
    assert!(checked.compat.dangling.is_empty());
    assert_eq!(
        checked.missing_assets.into_iter().collect::<Vec<_>>(),
        vec!["ASSETS/Zed/Gone.tex"],
        "a voice path is spelled in one language and loaded in the installed one"
    );
    assert_eq!(checked.not_repaired.get("unparsable"), Some(&1));
    assert!(!checked.game_unread);

    let after = WadFile::open(&wad).expect("open");
    let skin0 = after
        .read(wad_path_hash(SKIN0))
        .expect("read")
        .expect("bin");
    assert_eq!(
        skin0,
        naming(
            &[current],
            &[
                "ASSETS/Zed/Glow.tex",
                "ASSETS/Zed/Gone.tex",
                "ASSETS/Zed/Own.tex"
            ]
        )
    );
    assert_eq!(
        after.read(7).expect("read").expect("patch"),
        patch(&naming(
            &[],
            &["ASSETS/Zed/Glow.tex", "ASSETS/VO/pt_BR/Zed_audio.bnk"]
        ))
    );
    let _ = std::fs::remove_dir_all(&dir); // ignore-ok: cleanup
}
