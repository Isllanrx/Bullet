use super::*;

fn jax(name: &str) -> Game {
    let mut game = Game::new(name);
    game.chunked(JAX, BODY);
    game
}

#[test]
fn a_chunked_file_the_mod_replaces_is_placed_through_the_game_bin_that_names_it() {
    let mut game = jax("chunked");
    game.put(JAX, SKIN0, &bin(&[], &[BODY], 4000));
    let hosts = game.write();
    let planned = game.plan(&hosts, vec![game.texture(BODY)]);

    assert!(planned.redirected(BODY));
    let skin = planned.written(&hosts, SKIN0);
    assert_eq!(skin.len(), 1, "the game's BIN is rewritten in its own slot");
    assert!(!names(&skin[0], BODY), "it no longer names the game's file");
    assert_eq!(planned.outcome.carriers, vec![SKIN0.to_owned()]);
    assert_eq!((planned.outcome.wanted, planned.outcome.placed), (1, 1));
    assert_eq!(planned.pass.rewritten, 0, "no BIN of the mod was rewritten");
}

#[test]
fn a_file_that_shares_its_bytes_with_another_is_placed_and_the_other_stays() {
    let mut game = Game::new("shared");
    let same = noise(FILE_LEN, 9);
    game.put(JAX, BODY, &same);
    game.put(JAX, WEAPON, &same);
    game.put(JAX, SKIN0, &bin(&[], &[BODY, WEAPON], 4000));
    let hosts = game.write();
    let planned = game.plan(&hosts, vec![game.texture(BODY)]);

    assert!(planned.redirected(BODY));
    let skin = planned.written(&hosts, SKIN0);
    assert!(!names(&skin[0], BODY));
    assert!(names(&skin[0], WEAPON), "the other file keeps its name");
    assert!(planned.written(&hosts, WEAPON).is_empty());
}

#[test]
fn a_file_named_by_text_without_a_known_path_is_repointed_too() {
    let mut game = jax("text");
    game.put(JAX, SKIN0, &string_bin(BODY, 4000));
    let hosts = game.write();
    let mut nameless = game.texture(BODY);
    nameless.path.clear();
    let planned = game.plan(&hosts, vec![nameless]);

    assert!(planned.redirected(BODY));
    assert!(!names(&planned.written(&hosts, SKIN0)[0], BODY));
}

#[test]
fn every_loaded_bin_that_names_the_file_is_changed() {
    let mut game = jax("two");
    game.put(JAX, SKIN0, &bin(&[SHARED_BIN], &[BODY], 4000));
    game.put(JAX, SHARED_BIN, &bin(&[], &[BODY], 3000));
    let hosts = game.write();
    let planned = game.plan(&hosts, vec![game.texture(BODY)]);

    assert!(planned.redirected(BODY));
    for path in [SKIN0, SHARED_BIN] {
        let written = planned.written(&hosts, path);
        assert_eq!(written.len(), 1, "{path}");
        assert!(!names(&written[0], BODY), "{path}");
    }
}

#[test]
fn a_file_no_bin_names_is_reported_once_and_nothing_is_written() {
    let mut game = jax("unnamed");
    game.put(JAX, SKIN0, &bin(&[SHARED_BIN], &[WEAPON], 4000));
    game.put(JAX, SHARED_BIN, &bin(&[SKIN0], &[WEAPON], 3000));
    game.put(JAX, SKIN7, &bin(&[SHARED_BIN], &[WEAPON], 2000));
    let hosts = game.write();
    let planned = game.plan(&hosts, vec![game.texture(BODY)]);

    assert_eq!(planned.lost(), vec![(BODY, Lost::InNoLoadedBin)]);
    assert_eq!(planned.reads, 3, "each BIN is read once");
    assert!(planned.slots().is_empty());
    assert!(planned.outcome.carriers.is_empty());
}

#[test]
fn a_file_only_another_skin_names_is_found_in_the_skins_left() {
    let mut game = jax("other_skin");
    game.put(JAX, SKIN0, &bin(&[], &[WEAPON], 4000));
    game.put(JAX, SKIN7, &bin(&[], &[BODY], 4000));
    let hosts = game.write();
    let planned = game.plan(&hosts, vec![game.texture(BODY)]);

    assert!(planned.redirected(BODY));
    assert_eq!(planned.outcome.carriers, vec![SKIN7.to_owned()]);
}

#[test]
fn the_mods_own_version_of_a_bin_is_the_one_used() {
    let mut game = jax("own_bin");
    game.put(JAX, SKIN0, &bin(&[], &[BODY], 4000));
    game.put(JAX, SHARED_BIN, &bin(&[], &[BODY], 3000));
    let hosts = game.write();
    let own = bin(&[SHARED_BIN], &[], 3900);
    let own_skin = game.replacing(JAX, SKIN0, own.clone());
    let planned = game.plan(&hosts, vec![own_skin, game.texture(BODY)]);

    assert!(planned.redirected(BODY));
    assert_eq!(planned.outcome.carriers, vec![SHARED_BIN.to_owned()]);
    let skin = planned.written(&hosts, SKIN0);
    let texts = |payload: &[u8]| wanted::BinRefs::of(payload).expect("refs").strings;
    assert_eq!(skin.len(), 1);
    assert!(
        texts(&skin[0]).contains(&texts(&own)[0]),
        "the mod's BIN is kept"
    );
}

#[test]
fn a_mod_that_asks_for_nothing_never_opens_the_game_archive() {
    let mut game = Game::new("nothing");
    game.put(JAX, BODY, &noise(FILE_LEN * 2, 3));
    game.put(JAX, SKIN0, &bin(&[], &[BODY], 4000));
    let hosts = game.write();
    let whole = game.plan(&hosts, vec![game.texture(BODY)]);
    std::fs::write(game.mount(JAX), b"damaged").expect("damage");
    let damaged = game.plan(&hosts, vec![game.texture(BODY)]);

    assert!(!whole.slots().is_empty());
    assert_eq!(whole.slots(), damaged.slots());
    assert_eq!((whole.reads, damaged.reads, damaged.failures), (0, 0, 0));
    assert_eq!(damaged.outcome.wanted, 0);
}

#[test]
fn an_archive_that_cannot_be_read_counts_as_a_failure_and_the_plan_goes_on() {
    let mut game = jax("damaged");
    game.put(JAX, SKIN0, &bin(&[], &[BODY], 4000));
    let hosts = game.write();
    std::fs::write(game.mount(JAX), b"damaged").expect("damage");
    let planned = game.plan(&hosts, vec![game.texture(BODY)]);

    assert_eq!(planned.failures, 1, "the plan is not kept on disk");
    assert!(planned.slots().is_empty());
}

#[test]
fn the_same_mod_gives_the_same_bytes_twice() {
    let mut game = jax("twice");
    game.chunked(JAX, WEAPON);
    game.put(JAX, SKIN0, &bin(&[SHARED_BIN], &[BODY, WEAPON], 4000));
    game.put(JAX, SHARED_BIN, &bin(&[], &[WEAPON], 3000));
    let hosts = game.write();
    let mod_files = || vec![game.texture(BODY), game.texture(WEAPON)];
    let first = game.plan(&hosts, mod_files());

    assert_eq!(first.outcome.placed, 2);
    assert_eq!(first.slots(), game.plan(&hosts, mod_files()).slots());
}

#[test]
fn a_bin_that_fits_nowhere_leaves_its_files_out_and_their_slots_free() {
    let mut game = jax("no_room");
    game.chunked(JAX, WEAPON);
    game.put(JAX, SKIN0, &bin(&[SHARED_BIN], &[WEAPON], 4000));
    game.put(JAX, SHARED_BIN, &bin(&[], &[BODY], 3000));
    let mut hosts = game.write();
    let tight = wad_path_hash(SHARED_BIN);
    for slot in hosts
        .values_mut()
        .flatten()
        .filter(|s| s.path_hash == tight)
    {
        slot.spec.usz = 40;
    }
    let files = vec![game.texture(BODY), game.texture(WEAPON)];
    let planned = game.plan(&hosts, files.clone());

    assert_eq!(planned.lost(), vec![(BODY, Lost::BinNotWritable)]);
    assert!(planned.redirected(WEAPON), "the other files stay");
    assert!(planned.written(&hosts, SHARED_BIN).is_empty());
    assert_eq!(planned.pass.borrowed.len(), 1, "one donor for one file");

    let donor = &planned.pass.borrowed[0];
    let taken = (donor.wad_path.clone(), donor.data_offset);
    let around = game.plan_around(&hosts, files, std::slice::from_ref(&taken));
    let other = &around.pass.borrowed[0];
    assert!(around.redirected(WEAPON));
    assert_ne!(
        (other.wad_path.clone(), other.data_offset),
        taken,
        "a place that was taken before the first try stays taken in the next one"
    );
}

#[test]
fn a_file_only_the_champions_root_bin_names_stays_and_says_so() {
    let mut game = jax("root");
    game.put(JAX, SKIN0, &bin(&[ROOT], &[WEAPON], 4000));
    game.put(JAX, ROOT, &bin(&[], &[BODY], 4000));
    game.put(JAX, SKIN7, &bin(&[], &[WEAPON], 2000));
    let hosts = game.write();
    let planned = game.plan(&hosts, vec![game.texture(BODY)]);

    assert_eq!(planned.lost(), vec![(BODY, Lost::OnlyInRootBin)]);
    assert_eq!(planned.reads, 2, "the other skins are not searched");
    assert!(planned.slots().is_empty());
}

#[test]
fn a_unit_of_the_archive_is_found_through_the_words_of_its_champion() {
    let egg = "data/characters/jaxegg/skins/skin0.bin";
    let mut game = jax("unit");
    game.put(
        JAX,
        SKIN0,
        &string_bin("Characters/JaxEgg/CharacterRecords", 3000),
    );
    game.put(JAX, egg, &bin(&[], &[BODY], 4000));
    let hosts = game.write();
    let planned = game.plan(&hosts, vec![game.texture(BODY)]);

    assert!(planned.redirected(BODY));
    assert_eq!(planned.outcome.carriers, vec![egg.to_owned()]);
}

#[test]
fn a_map_file_is_placed_through_the_materials_of_every_variant_that_names_it() {
    let shipping = "data/maps/shipping/map11/map11.bin";
    let ground = "assets/maps/kitpieces/ground.tex";
    let variants =
        ["base", "bloom"].map(|v| format!("data/maps/mapgeometry/map11/{v}.materials.bin"));
    let mut game = Game::new("map");
    game.chunked(MAP, ground);
    game.put(
        MAP,
        shipping,
        &bin(
            &[
                "Maps/MapGeometry/Map11/Base",
                "Maps/MapGeometry/Map11/Bloom",
            ],
            &[],
            3000,
        ),
    );
    for (path, filler) in variants.iter().zip([4000, 4500]) {
        game.put(MAP, path, &bin(&[], &[ground], filler));
    }
    let hosts = game.write();
    let planned = game.plan(
        &hosts,
        vec![game.replacing(MAP, ground, noise(FILE_LEN, 8))],
    );

    assert!(planned.redirected(ground));
    for path in &variants {
        assert!(!names(&planned.written(&hosts, path)[0], ground), "{path}");
    }
}

#[test]
fn a_bin_whose_map_copy_cannot_be_written_is_not_used() {
    let mut game = jax("map_copy");
    let skin = bin(&[], &[BODY], 4000);
    game.put(JAX, SKIN0, &skin);
    game.put(MAP, SKIN0, &skin);
    game.put(MAP, SKIN7, &skin);
    let hosts = game.write();
    let planned = game.plan(&hosts, vec![game.texture(BODY)]);

    assert_eq!(planned.lost(), vec![(BODY, Lost::BinNotWritable)]);
    assert!(planned.slots().is_empty());
}

const HOLDERS: [&str; 6] = [
    JAX,
    "Champions/Ahri.wad.client",
    "Champions/Annie.wad.client",
    "Champions/Ashe.wad.client",
    "Champions/Lux.wad.client",
    "Champions/Zed.wad.client",
];

fn in_every_holder(game: &mut Game, holders: &[&'static str]) -> Vec<ModEntry> {
    let glow = text(FILE_LEN, 3);
    for archive in holders {
        game.put(archive, WEAPON, &glow);
    }
    let new = text(FILE_LEN - 1500, 4);
    let copies = holders.iter();
    copies
        .map(|archive| game.replacing(archive, WEAPON, new.clone()))
        .collect()
}

#[test]
fn a_file_six_archives_hold_goes_through_the_bin_of_the_mods_champion() {
    let mut game = jax("spread");
    game.put(JAX, SKIN0, &bin(&[], &[BODY, WEAPON], 4000));
    let mut entries = in_every_holder(&mut game, &HOLDERS);
    entries.push(game.texture(BODY));
    let hosts = game.write();
    let planned = game.plan(&hosts, entries);

    assert!(planned.redirected(BODY));
    assert!(planned.redirected(WEAPON));
    assert!(planned.written(&hosts, WEAPON).is_empty());
    assert!(planned.lost().is_empty());
}

#[test]
fn a_file_six_archives_hold_that_no_bin_names_stays_out_and_says_so() {
    let mut game = jax("spread_lost");
    let entries = in_every_holder(&mut game, &HOLDERS);
    let hosts = game.write();
    let planned = game.plan(&hosts, entries);

    assert!(planned.slots().is_empty());
    assert_eq!(planned.lost(), vec![(WEAPON, Lost::InTooManyArchives)]);
}

#[test]
fn a_file_five_archives_hold_is_still_written_in_place() {
    let mut game = jax("spread_five");
    let entries = in_every_holder(&mut game, &HOLDERS[..5]);
    let hosts = game.write();
    let planned = game.plan(&hosts, entries);

    assert_eq!(planned.written(&hosts, WEAPON).len(), 5);
    assert!(planned.lost().is_empty());
}
