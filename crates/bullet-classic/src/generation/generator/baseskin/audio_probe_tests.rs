use super::banks::{ParsedEventBank, localized_bank_path};
use super::units::{string_items, tag_prefix_end};
use crate::gear_toggle::h;
use crate::generator::StandardChampion;
use bullet_wad::hash::wad_path_hash;
use bullet_wad::prop::parse_prop_file;
use bullet_wad::prop::tree::{self, Value};
use bullet_wad::wad::WadFile;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

const GAME: &str = r"D:\Riot Games\League of Legends\Game";
const LOCALE: &str = "en_us";
const PLAY: u16 = 0x0403;

#[derive(Default)]
struct Audio {
    tags: Vec<String>,
    banks: Vec<String>,
    events: Vec<String>,
}

fn audio_of(bin: &[u8], into: &mut Audio) {
    let Ok(file) = parse_prop_file(bin) else {
        return;
    };
    for entry in file
        .entries
        .iter()
        .filter(|e| e.class_hash == h("SkinCharacterDataProperties"))
    {
        let Ok(fields) = tree::parse_fields(&entry.body) else {
            continue;
        };
        let Some(audio) = tree::field(&fields, h("skinAudioProperties")).and_then(Value::fields)
        else {
            continue;
        };
        into.tags.extend(string_items(audio, "tagEventList"));
        let units = tree::field(audio, h("bankUnits"))
            .and_then(Value::items)
            .unwrap_or_default();
        for unit in units.iter().filter_map(Value::fields) {
            into.banks.extend(string_items(unit, "bankPath"));
            into.events.extend(string_items(unit, "events"));
        }
    }
}

struct Sources {
    root: Option<PathBuf>,
    main: WadFile,
    locale: Option<WadFile>,
}

impl Sources {
    fn resolve(&self, path: &str) -> Option<(&'static str, Vec<u8>)> {
        let lower = path.to_ascii_lowercase();
        if let Some(bytes) = self
            .root
            .as_ref()
            .and_then(|root| std::fs::read(root.join(&lower)).ok())
        {
            return Some(("mod", bytes));
        }
        if let Ok(Some(bytes)) = self.main.read(wad_path_hash(&lower)) {
            return Some(("main", bytes));
        }
        let wad = self.locale.as_ref()?;
        let alt = localized_bank_path(&lower, LOCALE).unwrap_or_else(|| lower.clone());
        [lower, alt]
            .iter()
            .find_map(|p| wad.read(wad_path_hash(p)).ok().flatten())
            .map(|bytes| ("locale", bytes))
    }
}

#[derive(Default)]
struct Loaded {
    events: BTreeMap<u32, Vec<u32>>,
    objects: BTreeMap<u32, (u8, Vec<u8>)>,
    lines: Vec<String>,
    missing: Vec<String>,
}

fn fnv64(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |hash, b| {
        (hash ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
    })
}

fn load(sources: &Sources, banks: &[String]) -> Loaded {
    let mut loaded = Loaded::default();
    let unique: BTreeSet<String> = banks.iter().map(|b| b.to_ascii_lowercase()).collect();
    for path in unique {
        let Some((source, bytes)) = sources.resolve(&path) else {
            loaded.missing.push(path);
            continue;
        };
        loaded.lines.push(format!(
            "{path} hash={:016x} {source} {} B fnv={:016x}",
            wad_path_hash(&path),
            bytes.len(),
            fnv64(&bytes)
        ));
        if !path.ends_with(".bnk") {
            continue;
        }
        if let Ok(bank) = ParsedEventBank::parse_bytes(&bytes) {
            for id in bank.event_ids() {
                loaded
                    .events
                    .insert(id, bank.event_actions(id).unwrap_or_default());
            }
        }
        if let Ok(objects) = crate::sound_bank::parse(&bytes).and_then(|b| b.objects()) {
            for o in objects {
                loaded.objects.insert(o.id, (o.kind, o.payload));
            }
        }
    }
    loaded
}

fn playable(loaded: &Loaded, name: &str) -> bool {
    let Some(actions) = loaded.events.get(&crate::sound_bank::wwise_id(name)) else {
        return false;
    };
    actions.iter().any(|action| {
        let Some((_, payload)) = loaded.objects.get(action) else {
            return false;
        };
        let kind = payload
            .get(..2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .unwrap_or_default();
        let target = payload
            .get(2..6)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .unwrap_or_default();
        kind != PLAY || loaded.objects.contains_key(&target)
    })
}

fn posted_after_rebase(name: &str, original: &[String], generated: &[String]) -> Vec<String> {
    let Some(start) = tag_prefix_end(name) else {
        return vec![name.to_owned()];
    };
    let rest = &name[start..];
    let removed = original.iter().filter(|t| {
        !generated.iter().any(|g| g.eq_ignore_ascii_case(t))
            && rest.len() > t.len()
            && rest[..t.len()].eq_ignore_ascii_case(t)
            && rest.as_bytes()[t.len()] == b'_'
    });
    match removed.max_by_key(|t| t.len()) {
        Some(tag) => generated
            .iter()
            .map(|g| format!("{}{g}{}", &name[..start], &rest[tag.len()..]))
            .collect(),
        None => vec![name.to_owned()],
    }
}

fn generated_bins(root: &Path) -> Vec<Vec<u8>> {
    let Ok(characters) = std::fs::read_dir(root.join("data").join("characters")) else {
        return Vec::new();
    };
    characters
        .flatten()
        .filter_map(|c| std::fs::read(c.path().join("skins").join("skin0.bin")).ok())
        .collect()
}

fn probe(game: &Path, alias: &str, skin: u32) -> Vec<String> {
    let champions = game.join("DATA").join("FINAL").join("Champions");
    let open = |name: String| WadFile::open(&champions.join(name)).ok();
    let main = || open(format!("{alias}.wad.client")).expect("main wad");
    let locale = || open(format!("{alias}.en_US.wad.client"));
    let champion = StandardChampion::open(game, alias).expect("open");
    let lower = alias.to_ascii_lowercase();

    let mut original = Audio::default();
    let source = champion
        .read_skin_bin(&lower, skin)
        .expect("read")
        .expect("skin bin");
    audio_of(&source, &mut original);
    let mods = std::env::temp_dir().join(format!("bullet_audio_probe_{lower}_{skin}"));
    let _ = std::fs::remove_dir_all(&mods); // ignore-ok: probe output may not exist yet
    let folder = champion.build_mod(skin, None, &mods).expect("build");
    let root = mods
        .join(&folder)
        .join("WAD")
        .join(format!("{alias}.wad.client"));
    let mut generated = Audio::default();
    for bin in generated_bins(&root) {
        audio_of(&bin, &mut generated);
    }

    let before = load(
        &Sources {
            root: None,
            main: main(),
            locale: locale(),
        },
        &original.banks,
    );
    let after = load(
        &Sources {
            root: Some(root),
            main: main(),
            locale: locale(),
        },
        &generated.banks,
    );
    let mut lost = Vec::new();
    let mut kept = 0usize;
    let mut silent_before = 0usize;
    for name in original.events.iter().collect::<BTreeSet<_>>() {
        if !playable(&before, name) {
            silent_before += 1;
            continue;
        }
        let posted = posted_after_rebase(name, &original.tags, &generated.tags);
        if posted.iter().any(|p| playable(&after, p)) {
            kept += 1;
        } else {
            lost.push(format!("{name} -> {posted:?}"));
        }
    }
    println!(
        "== {alias} {skin}: tags {:?} -> {:?}; events {} playable_kept {kept} lost {} silent_in_game {silent_before}",
        original.tags,
        generated.tags,
        original.events.len(),
        lost.len()
    );
    for line in before.lines.iter() {
        println!("  original {line}");
    }
    for line in after.lines.iter() {
        println!("  patched  {line}");
    }
    for path in before.missing.iter().chain(after.missing.iter()) {
        println!("  MISSING bank {path}");
    }
    for name in lost.iter().take(25) {
        println!("  LOST {name}");
    }
    let _ = std::fs::remove_dir_all(&mods); // ignore-ok: probe output cleanup
    lost
}

#[test]
#[ignore = "reads the installed game; run with --ignored"]
fn every_event_the_skin_plays_in_game_still_plays_after_generation() {
    let game = Path::new(GAME);
    if !game.join("DATA/FINAL/Champions/Viego.wad.client").is_file() {
        return;
    }
    let mut lost = 0usize;
    for (alias, skin) in [("Viego", 43), ("Lux", 7), ("Vayne", 11), ("Yasuo", 77)] {
        lost += probe(game, alias, skin).len();
    }
    assert_eq!(
        lost, 0,
        "events the original skin plays are silent after generation"
    );
}
