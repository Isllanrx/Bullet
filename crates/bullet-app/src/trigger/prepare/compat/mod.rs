use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use bullet_inject::mod_compat::{Repairer, game_hash_set, mod_hashes, mod_wads};
use bullet_inject::overlay_builder::{game_identity, get_or_index_game};
use tracing::{debug, info, warn};

mod record;

use record::{Record, Verdict, files_stamp};

const MISSING_LISTED: usize = 3;

#[derive(Default)]
struct Findings {
    dangling: Vec<String>,
    unreadable: Vec<String>,
    missing: BTreeSet<String>,
    not_repaired: BTreeMap<&'static str, usize>,
    unchecked: usize,
    first_unchecked: Option<String>,
    unsettled: bool,
}

pub(crate) fn drop_incompatible_mods(
    staged: Vec<String>,
    mods_dir: &Path,
    game_dir: &Path,
) -> Vec<String> {
    let game = game_identity(game_dir);
    let known = Record::load(mods_dir, game);
    let mut verdicts: BTreeMap<&str, Verdict> = BTreeMap::new();
    for name in &staged {
        if let Some(verdict) = known.verdict_for(name, &mods_dir.join(name)) {
            verdicts.insert(name, verdict);
        }
    }
    debug!(
        mods = staged.len(),
        unchanged = verdicts.len(),
        "Custom mods compared with their last check"
    );
    let unknown: Vec<&str> = staged
        .iter()
        .map(String::as_str)
        .filter(|name| !verdicts.contains_key(name))
        .collect();
    if !unknown.is_empty() {
        let checked = check_mods(&unknown, mods_dir, game_dir);
        Record::remember(mods_dir, game, &checked);
        verdicts.extend(checked);
    }

    let mut kept = Vec::with_capacity(staged.len());
    for name in &staged {
        match verdicts.get(name.as_str()) {
            Some(verdict) if !verdict.dangling.is_empty() => warn!(
                mod_name = %name,
                dangling = ?verdict.dangling,
                "Custom mod is incompatible with the installed patch (its PROP links a .bin the \
                 game no longer has); dropped so it does not crash the game on the loading screen"
            ),
            _ => kept.push(name.clone()),
        }
    }
    kept
}

fn check_mods<'n>(
    names: &[&'n str],
    mods_dir: &Path,
    game_dir: &Path,
) -> BTreeMap<&'n str, Verdict> {
    let game = match get_or_index_game(game_dir) {
        Ok(game) => game,
        Err(e) => {
            warn!(
                error = %e,
                mods = names.len(),
                "Custom mods not checked against the installed patch: the game could not be indexed"
            );
            return BTreeMap::new();
        }
    };
    let game_hashes = game_hash_set(&game);
    let mut repairer = Repairer::new(&game, &game_hashes);
    names
        .iter()
        .map(|name| {
            let mod_dir = mods_dir.join(name);
            let found = check_mod(name, &mod_dir, &mut repairer);
            report(name, &found);
            let settled = !found.unsettled && found.unchecked == 0 && found.unreadable.is_empty();
            let verdict = Verdict {
                files: settled.then(|| files_stamp(&mod_dir)).flatten(),
                dangling: found.dangling,
            };
            (*name, verdict)
        })
        .collect()
}

fn check_mod(name: &str, mod_dir: &Path, repairer: &mut Repairer) -> Findings {
    let wads = mod_wads(mod_dir);
    let own = mod_hashes(&wads);
    let mut found = Findings::default();
    for wad in &wads {
        let checked = match repairer.check_and_repair(wad, &own) {
            Ok(checked) => checked,
            Err(e) => {
                found.unchecked += 1;
                found.first_unchecked.get_or_insert_with(|| e.to_string());
                continue;
            }
        };
        match checked.repair {
            Ok(repair) if !repair.relinks.is_empty() => info!(
                mod_name = %name,
                wad = %wad.display(),
                relinks = repair.relinks.len(),
                "Custom mod relinked to the files of the installed patch"
            ),
            Ok(_) => {}
            Err(e) => {
                found.unsettled = true;
                warn!(
                    mod_name = %name,
                    error = %e,
                    "Custom mod could not be relinked to the installed patch"
                );
            }
        }
        found.unsettled |= checked.game_unread;
        found.dangling.extend(checked.compat.dangling);
        found.unreadable.extend(checked.compat.unreadable);
        found.missing.extend(checked.missing_assets);
        for (reason, bins) in checked.not_repaired {
            *found.not_repaired.entry(reason).or_default() += bins;
        }
    }
    found
}

fn report(name: &str, found: &Findings) {
    if let Some(first_error) = &found.first_unchecked {
        warn!(
            mod_name = %name,
            unchecked = found.unchecked,
            first_error,
            "Custom mod WADs could not be checked against the installed patch; they are kept as they are"
        );
    }
    if let Some(first) = found.unreadable.first() {
        warn!(
            mod_name = %name,
            entries = found.unreadable.len(),
            first,
            "Custom mod has PROP entries that could not be read; it is kept as it is"
        );
    }
    if !found.missing.is_empty() || !found.not_repaired.is_empty() {
        let first: Vec<&String> = found.missing.iter().take(MISSING_LISTED).collect();
        info!(
            mod_name = %name,
            missing_assets = found.missing.len(),
            first = ?first,
            bins_not_repaired = ?found.not_repaired,
            "Custom mod names assets that neither it nor the installed game has; those parts may not show"
        );
    }
}

#[cfg(test)]
mod tests;
