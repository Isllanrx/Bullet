use std::path::{Path, PathBuf};

pub use bullet_core::tft::{TftCategory, TftLoadout, TftSwap};
use bullet_wad::hash::{prop_key_hash, wad_path_hash};
use bullet_wad::prop::{parse_prop_file, serialize_prop_file};
use bullet_wad::wad::WadFile;
use tracing::{debug, info, warn};

use crate::error::ClassicError;

mod catalog;

use catalog::{GLOBAL_WAD, GlobalCatalog, apply_catalog_swap};

pub const TFT_MOD_FOLDER: &str = "bullet_tft_cosmetics";
pub const DEFAULT_TACTICIAN_DONOR: &str = "data/characters/pettftavatar/skins/skin1.bin";
const COMPANIONS_WAD: &str = "Companions.wad.client";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TftSkip {
    InvalidPath,
    SameEntry,
    EntryMissing,
    NoCatalogBin,
    CatalogUnreadable,
    DonorItemMissing,
    TargetItemMissing,
}

impl TftSkip {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::InvalidPath => "invalid_path",
            Self::SameEntry => "same_entry",
            Self::EntryMissing => "entry_missing",
            Self::NoCatalogBin => "no_catalog_bin",
            Self::CatalogUnreadable => "catalog_unreadable",
            Self::DonorItemMissing => "donor_item_missing",
            Self::TargetItemMissing => "target_item_missing",
        }
    }
}

fn category_label(category: TftCategory) -> &'static str {
    match category {
        TftCategory::Tactician => "tactician",
        TftCategory::Boom => "boom",
        TftCategory::Portal => "portal",
        TftCategory::Arena => "arena",
    }
}

fn normalize_asset_path(raw: &str) -> Option<String> {
    let clean = raw
        .trim()
        .replace('\\', "/")
        .trim_start_matches('/')
        .to_ascii_lowercase();
    if clean.is_empty()
        || clean.contains("..")
        || !clean.starts_with("data/")
        || !clean
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'_' | b'-' | b'.'))
    {
        return None;
    }
    Some(clean)
}

fn prop_record_key_from_bin_path(bin_path: &str) -> Option<String> {
    let no_data = bin_path.strip_prefix("data/").unwrap_or(bin_path);
    let stem = no_data.strip_suffix(".bin")?;
    Some(stem.to_owned())
}

fn remap_prop_bytes(
    raw: &[u8],
    donor_path: &str,
    target_path: &str,
) -> Result<Vec<u8>, ClassicError> {
    let mut prop = parse_prop_file(raw)?;
    let target_key = prop_record_key_from_bin_path(target_path)
        .map(|k| prop_key_hash(&k))
        .unwrap_or(0);
    let donor_key = prop_record_key_from_bin_path(donor_path)
        .map(|k| prop_key_hash(&k))
        .unwrap_or(0);
    if target_key != 0 && donor_key != 0 && target_key != donor_key {
        for entry in &mut prop.entries {
            if entry.key_hash == target_key {
                entry.key_hash = donor_key;
            }
        }
    }
    Ok(serialize_prop_file(&prop)?)
}

fn candidate_wads(game_dir: &Path) -> [PathBuf; 3] {
    let final_dir = game_dir.join("DATA").join("FINAL");
    [
        final_dir.join(COMPANIONS_WAD),
        final_dir.join(GLOBAL_WAD),
        final_dir.join("TFTCommon.wad.client"),
    ]
}

fn read_target_bytes(
    game_dir: &Path,
    target_hash: u64,
) -> Result<Option<(Vec<u8>, PathBuf)>, ClassicError> {
    for wad_file_path in candidate_wads(game_dir) {
        if !wad_file_path.is_file() {
            continue;
        }
        let wad = WadFile::open(&wad_file_path)?;
        if let Some(raw) = wad.read(target_hash)? {
            return Ok(Some((raw, wad_file_path)));
        }
    }
    Ok(None)
}

fn apply_tactician_swap(
    game_dir: &Path,
    partial_dir: &Path,
    swap: &TftSwap,
) -> Result<Result<usize, TftSkip>, ClassicError> {
    let category = TftCategory::Tactician;
    let Some(donor) = normalize_asset_path(&swap.donor_path) else {
        warn!(donor = %swap.donor_path, ?category, "Invalid TFT donor path; skipped");
        return Ok(Err(TftSkip::InvalidPath));
    };
    let Some(target) = normalize_asset_path(&swap.target_path) else {
        warn!(target = %swap.target_path, ?category, "Invalid TFT target path; skipped");
        return Ok(Err(TftSkip::InvalidPath));
    };
    if donor == target {
        debug!(target = %target, ?category, "TFT swap names the same entry twice; skipped");
        return Ok(Err(TftSkip::SameEntry));
    }

    let hash = wad_path_hash(&target);
    let Some((raw, wad)) = read_target_bytes(game_dir, hash)? else {
        warn!(target = %target, ?category, "TFT target entry missing in the game archives; skipped");
        return Ok(Err(TftSkip::EntryMissing));
    };
    debug!(target = %target, ?category, wad = %wad.display(), "TFT target entry read");

    let output = if target.ends_with(".bin") && donor.ends_with(".bin") {
        remap_prop_bytes(&raw, &donor, &target)?
    } else {
        raw
    };

    let dst = partial_dir.join("WAD").join(COMPANIONS_WAD).join(&donor);
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let bytes = output.len();
    std::fs::write(&dst, output)?;
    Ok(Ok(bytes))
}

fn remove_dir_quiet(path: &Path) {
    if path.exists() {
        let _ = std::fs::remove_dir_all(path); // ignore-ok: cleanup of previous TFT staging dir
    }
}

pub fn build_tft_mod(
    game_dir: &Path,
    mods_dir: &Path,
    loadout: &TftLoadout,
) -> Result<Option<String>, ClassicError> {
    let started = std::time::Instant::now();
    let final_dir = mods_dir.join(TFT_MOD_FOLDER);
    if loadout.is_empty() {
        remove_dir_quiet(&final_dir);
        return Ok(None);
    }

    let partial = mods_dir.join(format!("{TFT_MOD_FOLDER}.partial"));
    remove_dir_quiet(&partial);
    std::fs::create_dir_all(partial.join("META"))?;

    let (mut names, mut applied, mut skipped, mut bytes) =
        (Vec::new(), Vec::new(), Vec::new(), 0usize);
    let pairs = [
        (TftCategory::Tactician, loadout.tactician.as_ref()),
        (TftCategory::Boom, loadout.boom.as_ref()),
        (TftCategory::Portal, loadout.portal.as_ref()),
        (TftCategory::Arena, loadout.arena.as_ref()),
    ];
    let mut global = GlobalCatalog::new(game_dir);

    for (category, swap) in pairs
        .into_iter()
        .filter_map(|(category, swap)| Some((category, swap?)))
    {
        let outcome = match category {
            TftCategory::Tactician => apply_tactician_swap(game_dir, &partial, swap)?,
            _ => apply_catalog_swap(&mut global, &partial, category, swap)?,
        };
        let label = category_label(category);
        match outcome {
            Ok(written) => {
                names.push(swap.name.clone());
                applied.push(format!("{label}: {}", swap.name));
                bytes += written;
            }
            Err(skip) => skipped.push(format!("{label}: {}", skip.as_str())),
        }
    }

    if applied.is_empty() {
        warn!(
            skipped = ?skipped,
            "No TFT cosmetic could be applied; the TFT mod is not built"
        );
        remove_dir_quiet(&partial);
        remove_dir_quiet(&final_dir);
        return Ok(None);
    }

    let info = serde_json::json!({
        "Author": "Bullet",
        "Description": names.join(", "),
        "Name": "Bullet TFT Cosmetics",
        "Version": "1.0.0"
    });
    let info_bytes = serde_json::to_vec(&info)
        .map_err(|e| ClassicError::Io(std::io::Error::other(e.to_string())))?;
    std::fs::write(partial.join("META").join("info.json"), info_bytes)?;

    remove_dir_quiet(&final_dir);
    crate::generator::publish_folder(&partial, &final_dir)?;
    info!(
        items = ?applied,
        skipped = ?skipped,
        bytes,
        elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        "TFT cosmetics mod built"
    );
    Ok(Some(TFT_MOD_FOLDER.to_owned()))
}

#[cfg(test)]
mod catalog_tests;
#[cfg(test)]
mod tests;
