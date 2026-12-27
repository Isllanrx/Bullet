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
fn installed_skins_with_forms_cycle_all_of_them() {
    let Some(game) = installed_game() else {
        return;
    };
    let mut stuck = Vec::new();
    for (alias, skin, forms) in [
        ("Jinx", 60, 3),
        ("Kaisa", 71, 3),
        ("Ahri", 86, 3),
        ("Ashe", 17, 2),
        ("Ezreal", 5, 3),
        ("MissFortune", 16, 4),
        ("Evelynn", 66, 2),
        ("Lillia", 46, 5),
        ("Senna", 56, 2),
        ("Tristana", 80, 3),
        ("Leona", 64, 2),
        ("Leona", 65, 2),
        ("Leona", 66, 2),
        ("Leona", 67, 2),
        ("Leona", 68, 2),
        ("Leona", 69, 2),
        ("Leona", 70, 2),
    ] {
        let last_form = h(&format!("BulletSwap{}", forms - 1)).to_le_bytes();
        let cycles = generated(&game, alias, skin)
            .iter()
            .any(|(_, bytes)| bytes.windows(4).any(|w| w == last_form));
        if !cycles {
            stuck.push((alias, skin));
        }
    }
    assert_eq!(stuck, Vec::new());
}

#[test]
fn the_installed_rumble_skin_shows_the_craters_with_the_explosion() {
    let Some(game) = installed_game() else {
        return;
    };
    let emitters: Vec<usize> = generated(&game, "Rumble", 3)
        .iter()
        .filter_map(|(_, bytes)| {
            let explosion = effect_behind(bytes, 0x74ad_149b)?;
            let entries = parse_prop_file(bytes).expect("bin").entries;
            let system = entries.iter().find(|e| e.key_hash == explosion)?;
            let fields = tree::parse_fields(&system.body).expect("fields");
            tree::field(&fields, h("complexEmitterDefinitionData"))
                .and_then(Value::items)
                .map(<[Value]>::len)
        })
        .collect();
    assert_eq!(emitters, vec![19]);
}

#[test]
fn installed_skins_with_effects_by_id_hold_them_in_the_final_file() {
    let Some(game) = installed_game() else {
        return;
    };
    let mut unchanged = Vec::new();
    for (alias, skin, key) in [
        ("Rumble", 3, 0x74ad_149b),
        ("Pyke", 45, 0x3f9f_85c6),
        ("Pyke", 47, 0x3f9f_85c6),
        ("DrMundo", 9, 0x651f_2702),
        ("Vladimir", 5, 0xb243_b7f5),
    ] {
        let champion = StandardChampion::open(&game, alias).expect("open the champion's archive");
        let source = champion
            .game_file(&skin_bin(&alias.to_ascii_lowercase(), skin))
            .expect("skin");
        let before = effect_behind(&source, key);
        let changed = generated(&game, alias, skin)
            .iter()
            .filter_map(|(_, bytes)| effect_behind(bytes, key))
            .any(|system| Some(system) != before);
        if !changed {
            unchanged.push((alias, skin));
        }
    }
    assert_eq!(unchanged, Vec::new());
}

fn holds(driver: &Value, marker: Option<u32>, triggered: bool) -> bool {
    let fields = driver.fields().unwrap_or_default();
    let listed = |name: &str| {
        tree::field(fields, h(name))
            .and_then(Value::items)
            .unwrap_or_default()
    };
    let inner = tree::field(fields, h("mDriver"));
    let is = |class: &str| driver.class() == Some(h(class));
    if is("OneTrueMaterialDriver") {
        return listed("mDrivers")
            .iter()
            .any(|d| holds(d, marker, triggered));
    }
    if is("AllTrueMaterialDriver") {
        return listed("mDrivers")
            .iter()
            .all(|d| holds(d, marker, triggered));
    }
    if is("NotMaterialDriver") {
        return !inner.is_some_and(|d| holds(d, marker, triggered));
    }
    if is("IsAnimationPlayingDynamicMaterialBoolDriver") {
        return false;
    }
    if is("SubmeshVisibilityBoolDriver") {
        return listed("Submeshes").iter().any(|p| p.as_u32() == marker);
    }
    inner.map_or(triggered, |d| holds(d, marker, triggered))
}

fn clashing_parts(conditions: &[Value], marker: Option<u32>, triggered: bool) -> usize {
    let mut shown = std::collections::BTreeSet::new();
    let mut hidden = std::collections::BTreeSet::new();
    for fields in conditions.iter().filter_map(Value::fields) {
        let owner = tree::field(fields, h("OwnerCondition"));
        if !owner.is_some_and(|driver| holds(driver, marker, triggered)) {
            continue;
        }
        for (name, parts) in [
            ("SubmeshesToShow", &mut shown),
            ("SubmeshesToHide", &mut hidden),
        ] {
            let listed = tree::field(fields, h(name))
                .and_then(Value::items)
                .unwrap_or_default();
            parts.extend(listed.iter().filter_map(Value::as_u32));
        }
    }
    shown.intersection(&hidden).count()
}

#[test]
fn installed_skins_whose_ability_and_forms_change_parts_never_hide_what_they_show() {
    let Some(game) = installed_game() else {
        return;
    };
    let mut clashes = Vec::new();
    for (alias, base) in [("Senna", 56), ("Ashe", 17), ("Lillia", 46)] {
        let champion = StandardChampion::open(&game, alias).expect("open the champion's archive");
        let family: Vec<u32> = champion
            .skin_numbers(100)
            .into_iter()
            .filter(|skin| {
                let path = skin_bin(&alias.to_ascii_lowercase(), *skin);
                let source = champion.game_file(&path).expect("skin");
                *skin == base || slot_identity(&source).expect("identity").parent == base
            })
            .collect();
        for skin in family {
            let conditions = conditions(&game, alias, skin);
            for form in 0..8 {
                let marker = (form > 0).then(|| h(&format!("BulletForm{form}")));
                for triggered in [false, true] {
                    let parts = clashing_parts(&conditions, marker, triggered);
                    if parts > 0 {
                        clashes.push((alias, skin, form, triggered, parts));
                    }
                }
            }
        }
    }
    assert_eq!(clashes, Vec::new());
}
