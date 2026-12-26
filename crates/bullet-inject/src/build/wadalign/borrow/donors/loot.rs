use crate::build::wadalign::borrow::index::prop_file_references;
use crate::build::wadalign::host_index::{HostIndex, wad_stamp};
use bullet_wad::hash::wad_path_hash;
use bullet_wad::{WadFile, error::WadError};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use tracing::{debug, info, warn};

const FOLDERS: [&str; 3] = [
    "assets/loot/companions/",
    "assets/ux/tft/rotationalshop/",
    "assets/ux/tft/mograph/playbooks/",
];

pub(super) const LISTED_BY: [u64; 6] = [
    0x0b13_4160_5714_8db0,
    0xdbf9_03fc_cde7_489d,
    0xc694_12c3_7de7_4409,
    0x4a01_c352_0416_b4da,
    0x2c05_5da5_fb55_52b0,
    0x2a2b_e92c_7eb8_27ae,
];

pub(super) const ALSO_USED_BY_GLOBAL: [u64; 2] = [0x5029_44bd_c106_fd04, 0xe32c_4a75_a52f_e7b4];
pub(super) const ALSO_USED_BY_UI: [u64; 1] = [0x5d45_ba5e_01bb_025f];

type Donors = Arc<HashMap<u64, String>>;
type Stamp = Option<(u64, u128)>;

struct Known {
    global: (PathBuf, Stamp),
    ui: (Option<PathBuf>, Stamp),
    donors: Donors,
}

static KNOWN: Mutex<Option<Known>> = Mutex::new(None);

#[derive(Debug, Default)]
struct Names {
    files: HashSet<u64>,
    texts: Vec<String>,
    missing: usize,
}

fn archive(hosts: &HostIndex, mount: &str) -> Option<PathBuf> {
    hosts
        .get(mount)
        .and_then(|slots| slots.first())
        .map(|slot| slot.wad_path.clone())
}

fn names_in(wad: &WadFile, bins: &[u64]) -> Result<Names, WadError> {
    let mut held: Vec<_> = bins.iter().filter_map(|bin| wad.entry(*bin)).collect();
    held.sort_by_key(|entry| entry.offset);
    let mut names = Names {
        missing: bins.len() - held.len(),
        ..Names::default()
    };
    for entry in held {
        let Some(data) = wad.read(entry.path_hash)? else {
            continue;
        };
        let (files, texts) = prop_file_references(&data)?;
        names.files.extend(files);
        names.texts.extend(
            texts
                .iter()
                .map(|text| String::from_utf8_lossy(text).into_owned()),
        );
    }
    Ok(names)
}

fn listed(wad: &WadFile) -> (Names, usize) {
    let mut all = Names::default();
    let mut unreadable = 0usize;
    let mut bins: Vec<u64> = LISTED_BY.to_vec();
    bins.sort_by_key(|bin| wad.entry(*bin).map(|entry| entry.offset));
    for bin in bins {
        match names_in(wad, &[bin]) {
            Ok(names) => {
                all.texts.extend(names.texts);
                all.missing += names.missing;
            }
            Err(e) => {
                unreadable += 1;
                debug!(bin = format!("{bin:016x}"), error = %e, "Loot list not readable; the files it names lend no slot");
            }
        }
    }
    (all, unreadable)
}

fn discover(global: &Path, ui: Option<&Path>) -> Result<HashMap<u64, String>, WadError> {
    let started = std::time::Instant::now();
    let wad = WadFile::open_toc_only(global)?;
    let (names, unreadable) = listed(&wad);
    let mut used = names_in(&wad, &ALSO_USED_BY_GLOBAL)?;
    if let Some(ui) = ui {
        let ui = names_in(&WadFile::open_toc_only(ui)?, &ALSO_USED_BY_UI)?;
        used.files.extend(ui.files);
        used.texts.extend(ui.texts);
        used.missing += ui.missing;
    }
    if used.missing > 0 || ui.is_none() {
        warn!(
            missing = used.missing,
            "The BINs that show some loot images outside the loot screens are not in the game archives; no loot image lends its slot"
        );
        return Ok(HashMap::new());
    }
    let mut excluded = used.files;
    excluded.extend(used.texts.iter().map(|text| wad_path_hash(text)));
    let donors: HashMap<u64, String> = names
        .texts
        .into_iter()
        .filter(|text| {
            let lower = text.to_ascii_lowercase();
            FOLDERS.iter().any(|folder| lower.starts_with(folder))
        })
        .map(|text| (wad_path_hash(&text), text))
        .filter(|(hash, _)| !excluded.contains(hash) && wad.contains(*hash))
        .collect();
    info!(
        donors = donors.len(),
        lists_missing = names.missing,
        lists_unreadable = unreadable,
        elapsed_ms = started.elapsed().as_millis(),
        "Loot images that lend slots listed from the installed game"
    );
    Ok(donors)
}

#[must_use]
pub fn loot_donors(hosts: &HostIndex) -> Donors {
    let Some(global) = archive(hosts, "global") else {
        return Donors::default();
    };
    let ui = archive(hosts, "ui");
    let stamps = (wad_stamp(&global), ui.as_deref().and_then(wad_stamp));
    let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(known) = known.as_ref()
        && stamps.0.is_some()
        && (&known.global.0, known.global.1) == (&global, stamps.0)
        && (&known.ui.0, known.ui.1) == (&ui, stamps.1)
    {
        return Arc::clone(&known.donors);
    }
    let donors = match discover(&global, ui.as_deref()) {
        Ok(donors) => Arc::new(donors),
        Err(e) => {
            warn!(error = %e, "Loot images not listed; only the fixed donors lend slots");
            return Donors::default();
        }
    };
    *known = Some(Known {
        global: (global, stamps.0),
        ui: (ui, stamps.1),
        donors: Arc::clone(&donors),
    });
    donors
}
