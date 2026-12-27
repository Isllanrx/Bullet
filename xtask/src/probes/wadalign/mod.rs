pub mod audit;
pub mod donors;
pub mod integrity;
mod measure;

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Instant;

use bullet_classic::generator::StandardChampion;
use bullet_classic::loading_name::{LoadingNamePick, build_loading_name_mod};
use bullet_inject::overlay_builder::OverlayEntry;
use bullet_inject::wadalign::borrow::{client_locales, discover_bank_donors, discover_font_donors};
use bullet_inject::wadalign::host_index;
use bullet_wad::CompressionType;

pub(super) fn parse_root(args: &[String]) -> (PathBuf, Option<PathBuf>, Vec<String>) {
    let mut root = None;
    let mut out = None;
    let mut rest = Vec::new();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--root" => root = iter.next().map(PathBuf::from),
            "--out" => out = iter.next().map(PathBuf::from),
            _ => rest.push(arg.clone()),
        }
    }
    let game = root.unwrap_or_else(|| crate::game_dir().expect("game dir"));
    let game = bullet_platform::paths::normalize_game_dir(&game).unwrap_or(game);
    (game, out, rest)
}

fn default_index_dir(game_dir: &Path) -> PathBuf {
    let exe = bullet_platform::game_version::game_exe(game_dir);
    let build = bullet_platform::game_version::read_time_date_stamp(&exe)
        .map(|stamp| stamp.to_string())
        .unwrap_or_else(|_| "unknown".to_owned());
    let fast_cache = PathBuf::from(r"F:\caches");
    if fast_cache.is_dir() {
        return fast_cache.join("bullet-game-index").join(build);
    }
    crate::bullet_data_dir()
        .join("cache")
        .join("game-index")
        .join(build)
}

pub(crate) fn run_game_index(args: &[String]) {
    let (game_dir, out_arg, _) = parse_root(args);
    let out_dir = out_arg.unwrap_or_else(|| default_index_dir(&game_dir));
    let started = Instant::now();

    let locales = client_locales(&game_dir);
    let hosts = match host_index::build_for(&game_dir, &HashSet::new()) {
        Ok(h) => h,
        Err(e) => {
            eprintln!("[ERROR] host_index::build_for failed: {e}");
            std::process::exit(1);
        }
    };
    let font_donors = discover_font_donors(&game_dir, &hosts);
    let mut font_rows: Vec<serde_json::Value> = Vec::new();
    if let Some(ui_slots) = hosts.get("ui") {
        for slot in ui_slots {
            if let Some(path) = font_donors.get(&slot.path_hash) {
                font_rows.push(serde_json::json!({
                    "path": path,
                    "usz": slot.spec.usz,
                    "csz": slot.spec.csz,
                    "offset": slot.data_offset,
                }));
            }
        }
    }
    font_rows.sort_by(|a, b| {
        b["usz"]
            .as_u64()
            .unwrap_or(0)
            .cmp(&a["usz"].as_u64().unwrap_or(0))
    });

    let mut wad_counts: BTreeMap<String, usize> = BTreeMap::new();
    for (mount, slots) in &hosts {
        wad_counts.insert(mount.clone(), slots.len());
    }

    let bank_donors =
        discover_bank_donors(&hosts, &HashSet::new(), &HashSet::new(), &HashSet::new());

    let summary = serde_json::json!({
        "game_dir": game_dir.display().to_string(),
        "elapsed_ms": started.elapsed().as_millis(),
        "locales": locales.iter().collect::<Vec<_>>(),
        "indexed_wads": wad_counts,
        "font_donors_count": font_rows.len(),
        "font_donors": font_rows,
        "map_bank_donors_count": bank_donors.len(),
        "map_bank_donors": bank_donors.iter().map(|b| serde_json::json!({
            "path": b.path,
            "kind": format!("{:?}", b.kind),
            "compression": format!("{:?}", b.spec.kind),
            "usz": b.spec.usz,
            "csz": b.spec.csz,
            "tier": b.tier,
        })).collect::<Vec<_>>(),
    });

    if let Err(e) = std::fs::create_dir_all(&out_dir) {
        eprintln!("[ERROR] cannot create {}: {e}", out_dir.display());
        std::process::exit(1);
    }
    let out_file = out_dir.join("summary.json");
    let encoded = serde_json::to_vec_pretty(&summary).expect("serialize summary");
    if let Err(e) = std::fs::write(&out_file, encoded) {
        eprintln!("[ERROR] cannot write {}: {e}", out_file.display());
        std::process::exit(1);
    }

    println!(
        "Game index written to {} ({} ms)",
        out_file.display(),
        started.elapsed().as_millis()
    );
    println!("  Locales: {:?}", locales);
    println!("  Indexed lender WADs: {:?}", wad_counts);
    println!("  Dynamic font donors (ux/fonts): {}", font_rows.len());
    for row in font_rows.iter().take(6) {
        println!(
            "    font usz={} csz={} {}",
            row["usz"], row["csz"], row["path"]
        );
    }
    println!("  Map bank donors: {}", bank_donors.len());
}

pub(super) fn decoded_bin(entry: &OverlayEntry) -> Option<Vec<u8>> {
    match CompressionType::from_type_byte(entry.kind) {
        Ok(CompressionType::Raw) => Some(entry.data.clone()),
        Ok(CompressionType::Zstd) => {
            bullet_wad::writer::decode_zstd_bounded(&entry.data, entry.uncompressed_size)
        }
        _ => None,
    }
}

pub(crate) fn run_wadalign_probe(args: &[String]) {
    let (game_dir, _, rest) = parse_root(args);
    let mut run = measure::Run {
        repeat: 1,
        warm: false,
        kept: None,
    };
    let mut mods_dir = None;
    let mut specs = Vec::new();
    let mut iter = rest.into_iter();
    while let Some(arg) = iter.next() {
        if arg == "--warm" {
            run.warm = true;
        } else if arg == "--repeat" {
            run.repeat = iter.next().and_then(|n| n.parse().ok()).unwrap_or(1).max(1);
        } else if arg == "--mods-dir" {
            mods_dir = iter.next().map(PathBuf::from);
        } else if arg == "--kept" {
            run.kept = iter.next().map(PathBuf::from);
        } else if arg == "--cache" {
            if let Some(dir) = iter.next() {
                bullet_wad::align::set_large_chunk_cache_dir(Path::new(&dir));
            }
        } else {
            specs.push(arg);
        }
    }
    if let Some(dir) = mods_dir {
        let label = format!("{}:", specs.join("+"));
        if specs.is_empty() || measure::measure(&game_dir, &dir, &specs, &label, &run) > 0 {
            std::process::exit(1);
        }
        return;
    }
    let specs = if specs.is_empty() {
        vec![
            "Viego:43".to_owned(),
            "Lux:7".to_owned(),
            "Twitch:45".to_owned(),
            "Zed:13".to_owned(),
            "Malzahar:7".to_owned(),
        ]
    } else {
        specs
    };

    let staging =
        std::env::temp_dir().join(format!("bullet-wadalign-probe-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&staging); // ignore-ok: clean scratch folder before probe
    std::fs::create_dir_all(&staging).expect("create staging dir");

    let mut failures = 0usize;
    for spec in &specs {
        let Some((alias, skin_str)) = spec.split_once(':') else {
            eprintln!("[ERROR] expected Alias:Skin, got '{spec}'");
            failures += 1;
            continue;
        };
        let Ok(skin) = skin_str.parse::<u32>() else {
            eprintln!("[ERROR] invalid skin number in '{spec}'");
            failures += 1;
            continue;
        };
        let t0 = Instant::now();
        let champion = match StandardChampion::open(&game_dir, alias) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("[FAIL] {spec}: open failed: {e}");
                failures += 1;
                continue;
            }
        };
        let folder = match champion.build_mod(skin, None, &staging) {
            Ok(f) => f,
            Err(e) => {
                eprintln!("[FAIL] {spec}: build_mod failed: {e}");
                failures += 1;
                continue;
            }
        };
        let gen_ms = t0.elapsed().as_millis();
        let mut active_mods = vec![folder.clone()];
        let pick = LoadingNamePick {
            mod_folder: staging.join(&folder),
            alias: None,
            skin_id: 1000 + skin,
            parent_skin_id: None,
            classic_slots: Vec::new(),
        };
        let has_loading_name = build_loading_name_mod(&game_dir, &staging, &[pick], &[])
            .map(|ln| {
                active_mods.push(ln);
                true
            })
            .unwrap_or(false);

        failures += measure::measure(
            &game_dir,
            &staging,
            &active_mods,
            &format!("{spec}: gen={gen_ms}ms ln={has_loading_name}"),
            &run,
        );
        let _ = std::fs::remove_dir_all(staging.join(&folder)); // ignore-ok: probe scratch cleanup
    }

    let _ = std::fs::remove_dir_all(&staging); // ignore-ok: probe root cleanup
    if failures > 0 {
        std::process::exit(1);
    }
}
