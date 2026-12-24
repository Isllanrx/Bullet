use super::*;

#[test]
fn an_installed_skin_with_forms_throws_a_full_effect() {
    let Some(game) = installed_game() else {
        return;
    };
    for skin in [29, 30] {
        let full = generated(&game, "Katarina", skin).iter().any(|(_, bytes)| {
            let entries = parse_prop_file(bytes).map_or_else(|_| Vec::new(), |file| file.entries);
            entries.iter().any(|e| {
                let thrown = effect_behind(bytes, 0xc6e4_f072);
                let fields = tree::parse_fields(&e.body).expect("fields");
                Some(e.key_hash) == thrown
                    && tree::field(&fields, h("complexEmitterDefinitionData"))
                        .and_then(Value::items)
                        .is_some_and(|emitters| emitters.len() >= 6)
            })
        });
        assert!(full, "{skin}");
    }
}

#[test]
fn installed_skins_with_three_forms_cycle_all_of_them() {
    let Some(game) = installed_game() else {
        return;
    };
    let last_form = h("BulletSwap2").to_le_bytes();
    for (alias, skin) in [("Jinx", 60), ("Kaisa", 71), ("Ahri", 86)] {
        let cycles = generated(&game, alias, skin)
            .iter()
            .any(|(_, bytes)| bytes.windows(4).any(|w| w == last_form));
        assert!(cycles, "{alias} {skin}");
    }
}

#[test]
fn the_installed_rumble_skin_shows_the_craters_with_the_explosion() {
    let Some(game) = installed_game() else {
        return;
    };
    let champion = StandardChampion::open(&game, "Rumble").expect("open the champion's archive");
    let source = champion.game_file(&skin_bin("rumble", 3)).expect("skin");
    let fixed = champion
        .with_fixed_look(&source, 3, source.clone())
        .expect("read the skin");
    let explosion = effect_behind(&fixed, 0x74ad_149b);
    let file = parse_prop_file(&fixed).expect("bin");
    let system = file.entries.iter().find(|e| Some(e.key_hash) == explosion);
    let fields = tree::parse_fields(&system.expect("explosion").body).expect("fields");
    let emitters = tree::field(&fields, h("complexEmitterDefinitionData")).and_then(Value::items);
    assert_eq!(emitters.map(<[Value]>::len), Some(19));
}
