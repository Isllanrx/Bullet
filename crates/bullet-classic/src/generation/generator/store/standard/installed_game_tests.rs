use std::path::PathBuf;

use bullet_wad::prop::parse_prop_file;
use bullet_wad::prop::tree::{self, Value};

use super::*;
use crate::clip_looks::{clip_looks, clip_looks_of};
use crate::gear_toggle::h;
use crate::special_looks::special_looks_of;
use crate::vfx_markers::raw_text;

const DEFAULT_GAME: &str = r"D:\Riot Games\League of Legends\Game";

fn installed_game() -> Option<PathBuf> {
    let game = std::env::var_os("BULLET_GAME_DIR")
        .map_or_else(|| PathBuf::from(DEFAULT_GAME), PathBuf::from);
    game.join("DATA/FINAL/Champions/Rumble.wad.client")
        .is_file()
        .then_some(game)
}

fn effect_behind(bytes: &[u8], key: u32) -> Option<u32> {
    let file = parse_prop_file(bytes).expect("parse the skin");
    file.entries
        .iter()
        .filter(|e| e.class_hash == h("ResourceResolver"))
        .flat_map(|e| tree::parse_fields(&e.body).expect("table fields"))
        .find_map(|field| match field.value {
            Value::Map { entries, .. } => entries
                .iter()
                .find(|(k, _)| k.as_u32() == Some(key))
                .and_then(|(_, system)| system.as_u32()),
            _ => None,
        })
}

fn mentions_field(value: &Value, name: &str) -> bool {
    match value {
        Value::Struct { fields, .. } => fields
            .iter()
            .any(|f| f.name == h(name) || mentions_field(&f.value, name)),
        Value::List { items, .. } => items.iter().any(|item| mentions_field(item, name)),
        _ => false,
    }
}

fn scripts(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::Struct { fields, .. } => fields.iter().for_each(|f| {
            if f.name == h("mScriptName") {
                out.extend(raw_text(&f.value));
            }
            scripts(&f.value, out);
        }),
        Value::List { items, .. } => items.iter().for_each(|item| scripts(item, out)),
        _ => {}
    }
}

fn generated(game: &Path, alias: &str, skin: u32) -> Vec<(PathBuf, Vec<u8>)> {
    let champion = StandardChampion::open(game, alias).expect("open the champion's archive");
    let dir = std::env::temp_dir().join(format!(
        "bullet_state_{alias}_{skin}_{}",
        std::process::id()
    ));
    let folder = champion
        .build_mod(skin, None, &dir)
        .expect("generate the skin");
    let root = dir
        .join(folder)
        .join("WAD")
        .join(format!("{alias}.wad.client"));
    let mut out = Vec::new();
    let mut open = vec![root.clone()];
    while let Some(next) = open.pop() {
        for entry in std::fs::read_dir(next).expect("generated folder") {
            let path = entry.expect("generated entry").path();
            if path.is_dir() {
                open.push(path);
            } else if path.extension().is_some_and(|e| e == "bin") {
                let bytes = std::fs::read(&path).expect("generated bin");
                let inner = path.strip_prefix(&root).expect("inside the mod");
                out.push((inner.to_path_buf(), bytes));
            }
        }
    }
    let _ = std::fs::remove_dir_all(&dir); // ignore-ok: fixture cleanup
    out
}

fn clip_buffs(game: &Path, alias: &str, skin: u32) -> Vec<String> {
    let mut out = Vec::new();
    for (path, bytes) in generated(game, alias, skin) {
        if !path.to_string_lossy().contains("animations") {
            continue;
        }
        for entry in parse_prop_file(&bytes).expect("parse the graph").entries {
            let mut fields = tree::parse_fields(&entry.body).expect("graph fields");
            for (_, clip) in crate::clip_alias::clip_entries(&mut fields)
                .into_iter()
                .flatten()
            {
                scripts(clip, &mut out);
            }
        }
    }
    out
}

fn conditions(game: &Path, alias: &str, skin: u32) -> Vec<Value> {
    let main = PathBuf::from(skin_bin(&alias.to_ascii_lowercase(), 0));
    let bytes = generated(game, alias, skin)
        .into_iter()
        .find_map(|(path, bytes)| (path == main).then_some(bytes))
        .expect("skin0.bin");
    let file = parse_prop_file(&bytes).expect("parse skin0.bin");
    let entry = file
        .entries
        .iter()
        .find(|e| e.class_hash == h("SkinCharacterDataProperties"))
        .expect("skin object");
    let fields = tree::parse_fields(&entry.body).expect("skin fields");
    tree::field(&fields, h("PersistentEffectConditions"))
        .and_then(Value::items)
        .map(<[Value]>::to_vec)
        .unwrap_or_default()
}

fn screen_effect_spells(conditions: &[Value]) -> Vec<String> {
    let mut out = Vec::new();
    for condition in conditions {
        if mentions_field(condition, "AttachToCamera")
            && mentions_field(condition, "mAnimationNames")
        {
            scripts(condition, &mut out);
        }
    }
    out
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
fn installed_skins_get_the_screen_effect_of_their_spell() {
    let Some(game) = installed_game() else {
        return;
    };
    for (alias, skin, spell) in [
        ("Caitlyn", 11, "CaitlynR"),
        ("Caitlyn", 21, "CaitlynR"),
        ("Caitlyn", 22, "CaitlynR"),
        ("Katarina", 12, "KatarinaR"),
        ("Katarina", 13, "KatarinaR"),
        ("Pyke", 16, "PykeW"),
        ("Renekton", 26, "RenektonReignOfTheTyrant"),
        ("Vayne", 11, "VayneInquisition"),
        ("Vayne", 25, "VayneInquisition"),
        ("Yone", 19, "YoneE"),
    ] {
        let found = screen_effect_spells(&conditions(&game, alias, skin));
        assert_eq!(found, vec![spell.to_owned()], "{alias} {skin}");
    }
}

#[test]
fn the_installed_garen_skins_light_both_jets_while_the_q_lasts() {
    let Some(game) = installed_game() else {
        return;
    };
    for skin in [22, 23] {
        let held: Vec<Value> = conditions(&game, "Garen", skin)
            .into_iter()
            .filter(|c| mentions_field(c, "boneName"))
            .collect();
        let mut spells = Vec::new();
        held.iter().for_each(|c| scripts(c, &mut spells));
        assert!(spells.contains(&"GarenQ".to_owned()), "{skin}: {spells:?}");
    }
}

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
fn installed_skins_get_the_parts_and_effects_of_their_id() {
    let Some(game) = installed_game() else {
        return;
    };
    let mut untouched = Vec::new();
    for (alias, skin) in [
        ("Rumble", 3),
        ("Pyke", 45),
        ("Pyke", 47),
        ("Chogath", 7),
        ("DrMundo", 9),
        ("Vladimir", 5),
        ("Jax", 14),
    ] {
        let champion = StandardChampion::open(&game, alias).expect("open the champion's archive");
        let source = champion
            .game_file(&skin_bin(&alias.to_ascii_lowercase(), skin))
            .expect("skin");
        let fixed = champion
            .with_fixed_look(&source, skin, source.clone())
            .expect("read the skin");
        if fixed == source {
            untouched.push((alias, skin));
        }
    }
    assert_eq!(untouched, Vec::new());
}

#[test]
fn installed_skins_with_special_clips_follow_their_state() {
    let Some(game) = installed_game() else {
        return;
    };
    let mut refused = Vec::new();
    for (alias, skin) in [
        ("Darius", 15),
        ("Darius", 64),
        ("Lucian", 8),
        ("Lucian", 72),
        ("MasterYi", 11),
        ("Kayn", 2),
        ("Kayn", 20),
        ("Ekko", 19),
        ("Ekko", 56),
        ("Brand", 4),
        ("Yasuo", 9),
        ("Yasuo", 87),
        ("Vayne", 64),
    ] {
        let champion = StandardChampion::open(&game, alias).expect("open the champion's archive");
        let main = alias.to_ascii_lowercase();
        let source = champion.game_file(&skin_bin(&main, skin)).expect("skin");
        let (path, key) = champion.skin_graph(&source).expect("graph").expect("graph");
        let graph = champion.game_file(&path).expect("graph file");
        let record = champion.game_file(&character_bin(&main)).expect("record");
        let looks = clip_looks_of(alias, &[skin]);
        if let Err(reason) = clip_looks(&graph, key, &record, &looks).expect("parses") {
            refused.push((alias, skin, reason));
        }
    }
    assert_eq!(refused, Vec::new());
}

#[test]
fn installed_skins_with_a_special_look_follow_its_state() {
    let Some(game) = installed_game() else {
        return;
    };
    let mut refused = Vec::new();
    for (alias, skin) in [
        ("MasterYi", 9),
        ("Kaisa", 40),
        ("Kaisa", 41),
        ("Evelynn", 7),
        ("Evelynn", 15),
        ("Evelynn", 31),
        ("Irelia", 37),
        ("Samira", 30),
        ("Lillia", 46),
        ("Senna", 56),
        ("Ashe", 17),
        ("Riven", 16),
        ("Kayn", 2),
        ("Lucian", 72),
    ] {
        let champion = StandardChampion::open(&game, alias).expect("open the champion's archive");
        let source = champion
            .game_file(&skin_bin(&alias.to_ascii_lowercase(), skin))
            .expect("skin");
        let parent = slot_identity(&source).expect("identity").parent;
        let looks = special_looks_of(alias, &[skin, parent]);
        assert!(!looks.is_empty(), "{alias} {skin}");
        for look in looks {
            let shown = champion.shown_special_look(&source, &source, look);
            if let Err(reason) = shown.expect("read the skin") {
                refused.push((alias, skin, parent, reason));
            }
        }
    }
    assert_eq!(refused, Vec::new());
}

#[test]
fn installed_skins_answer_to_the_default_names_of_their_effects() {
    let Some(game) = installed_game() else {
        return;
    };
    for (alias, skin, key, system) in [
        ("Karma", 54, 0x0e3d_0d19, 0xc930_f3b4),
        ("Karma", 54, 0x7be9_e3c0, 0x3527_5c39),
        ("Karma", 70, 0x0e3d_0d19, 0xe2c0_99bc),
        ("Karma", 70, 0x7be9_e3c0, 0x87b3_93ed),
        ("Jhin", 5, 0x5f46_ff9c, 0x0c11_c355),
        ("Jhin", 37, 0x5f46_ff9c, 0x7dd7_2f89),
    ] {
        let main = PathBuf::from(skin_bin(&alias.to_ascii_lowercase(), 0));
        let (_, bytes) = generated(&game, alias, skin)
            .into_iter()
            .find(|(path, _)| *path == main)
            .expect("skin0.bin");
        assert_eq!(effect_behind(&bytes, key), Some(system), "{alias} {skin}");
    }
}

#[test]
fn installed_skins_whose_screen_effect_names_no_spell_are_left_alone() {
    let Some(game) = installed_game() else {
        return;
    };
    for (alias, skin) in [("Lux", 18), ("LeeSin", 31), ("Kaisa", 40), ("Kayn", 8)] {
        let found = screen_effect_spells(&conditions(&game, alias, skin));
        assert!(found.is_empty(), "{alias} {skin}: {found:?}");
    }
}

#[test]
fn the_installed_rumble_skin_holds_its_flame_on_the_arm() {
    let Some(game) = installed_game() else {
        return;
    };
    let held = conditions(&game, "Rumble", 3);
    let mut spells = Vec::new();
    held.iter()
        .for_each(|condition| scripts(condition, &mut spells));
    let flame = spells
        .iter()
        .filter(|s| s.as_str() == "RumbleFlameThrower")
        .count();
    assert_eq!(flame, 2, "{spells:?}");
    assert!(spells.contains(&"RumbleOverheat".to_owned()));
}

#[test]
fn a_changed_graph_never_shares_its_name_with_the_game_graph() {
    let Some(game) = installed_game() else {
        return;
    };
    for (alias, skin) in [("Rumble", 3), ("Garen", 13), ("Garen", 44)] {
        let champion = StandardChampion::open(&game, alias).expect("open the archive");
        let main = alias.to_ascii_lowercase();
        let source = champion.wad.read(wad_path_hash(&skin_bin(&main, skin)));
        let source = source.expect("read").expect("the skin's own bin");
        let before = champion.skin_graph_key(&source).expect("graph");
        let files = generated(&game, alias, skin);
        let skin0 = files
            .iter()
            .find(|(path, _)| *path == Path::new(&skin_bin(&main, 0)));
        let (_, skin0) = skin0.expect("skin0.bin");
        let used = champion.skin_graph_key(skin0).expect("graph").expect("key");
        assert_ne!(Some(used), before, "{alias} {skin}");
        let graphs: Vec<_> = files
            .iter()
            .filter(|(path, _)| path.to_string_lossy().contains("animations"))
            .collect();
        assert_eq!(graphs.len(), 1, "{alias} {skin}");
        let (path, graph) = graphs[0];
        let inner = path.to_string_lossy().replace('\\', "/");
        let in_game = champion.wad.read(wad_path_hash(&inner)).expect("read");
        assert!(in_game.is_none(), "{inner} is a file of the game");
        let graph = parse_prop_file(graph).expect("graph");
        assert!(graph.entries.iter().any(|e| e.key_hash == used));
        let links = parse_prop_file(skin0).expect("skin0.bin").links;
        assert!(links.iter().any(|link| link.eq_ignore_ascii_case(&inner)));
    }
}

#[test]
fn installed_clip_variants_follow_a_state_and_never_a_way_out_of_one() {
    let Some(game) = installed_game() else {
        return;
    };
    let rumble = clip_buffs(&game, "Rumble", 3);
    let follow = rumble
        .iter()
        .filter(|buff| buff.as_str() == "RumbleFlameThrower")
        .count();
    assert_eq!(follow, 7, "{rumble:?}");
    assert!(!clip_buffs(&game, "Blitzcrank", 29).contains(&"PowerFist".to_owned()));
}
