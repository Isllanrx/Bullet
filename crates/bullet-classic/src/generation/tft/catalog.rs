use std::collections::HashMap;
use std::path::Path;

use bullet_wad::hash::prop_key_hash;
use bullet_wad::prop::tree::{Field, Value, field_mut, parse_fields, write_fields};
use bullet_wad::prop::{PropFile, field_value, is_prop, parse_prop_file, serialize_prop_file};
use bullet_wad::wad::{WadEntry, WadFile};
use tracing::{debug, info, warn};

use super::{TftCategory, TftSkip, TftSwap};
use crate::error::ClassicError;

pub(super) const GLOBAL_WAD: &str = "Global.wad.client";
const CATALOG_ENTRY_FIELD: &str = "catalogEntry";
const ITEM_ID_FIELD: &str = "itemID";
const SCAN_PREFIX_BYTES: usize = 16 * 1024;
const SCAN_MAX_ENTRY_BYTES: usize = 32 * 1024 * 1024;
const CATALOG_CATEGORIES: [TftCategory; 3] =
    [TftCategory::Boom, TftCategory::Portal, TftCategory::Arena];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct CatalogBin {
    pub class: &'static str,
    pub wad_hash: u64,
}

pub(super) fn catalog_bin(category: TftCategory) -> Option<CatalogBin> {
    let (class, wad_hash) = match category {
        TftCategory::Tactician => return None,
        TftCategory::Boom => ("TFTDamageSkin", 0xc694_12c3_7de7_4409),
        TftCategory::Portal => ("TftZoomSkin", 0x2c05_5da5_fb55_52b0),
        TftCategory::Arena => ("TftMapSkin", 0x4a01_c352_0416_b4da),
    };
    Some(CatalogBin { class, wad_hash })
}

pub(super) struct GlobalCatalog<'a> {
    game_dir: &'a Path,
    wad: Option<WadFile>,
    scanned: Option<HashMap<u32, u64>>,
}

impl<'a> GlobalCatalog<'a> {
    pub(super) fn new(game_dir: &'a Path) -> Self {
        Self {
            game_dir,
            wad: None,
            scanned: None,
        }
    }

    fn wad(&mut self) -> Result<&WadFile, ClassicError> {
        if self.wad.is_none() {
            let path = self.game_dir.join("DATA").join("FINAL").join(GLOBAL_WAD);
            self.wad = Some(WadFile::open(&path)?);
        }
        self.wad
            .as_ref()
            .ok_or_else(|| ClassicError::Bin("Global archive could not be kept open".into()))
    }

    fn locate(&mut self, bin: CatalogBin) -> Result<Option<(u64, PropFile)>, ClassicError> {
        let class = prop_key_hash(bin.class);
        if let Some(prop) = read_with_class(self.wad()?, bin.wad_hash, class)? {
            return Ok(Some((bin.wad_hash, prop)));
        }
        warn!(
            class = bin.class,
            wad_hash = format!("{:016x}", bin.wad_hash),
            "TFT catalog bin is not at its known path; scanning Global for its class"
        );
        if self.scanned.is_none() {
            let found = scan_classes(self.wad()?);
            self.scanned = Some(found);
        }
        let Some(hash) = self.scanned.as_ref().and_then(|s| s.get(&class)).copied() else {
            return Ok(None);
        };
        Ok(read_with_class(self.wad()?, hash, class)?.map(|prop| (hash, prop)))
    }
}

fn read_with_class(wad: &WadFile, hash: u64, class: u32) -> Result<Option<PropFile>, ClassicError> {
    let Some(raw) = wad.read(hash)? else {
        return Ok(None);
    };
    if raw.get(0..4) != Some(b"PROP".as_slice()) {
        return Ok(None);
    }
    let prop = parse_prop_file(&raw)?;
    Ok(prop
        .entries
        .iter()
        .any(|entry| entry.class_hash == class)
        .then_some(prop))
}

fn mentions_class(prefix: &[u8], class: u32) -> bool {
    let needle = class.to_le_bytes();
    prefix.windows(4).any(|window| window == needle)
}

fn scan_classes(wad: &WadFile) -> HashMap<u32, u64> {
    let wanted: Vec<u32> = CATALOG_CATEGORIES
        .into_iter()
        .filter_map(catalog_bin)
        .map(|bin| prop_key_hash(bin.class))
        .collect();
    let mut toc: Vec<&WadEntry> = wad
        .toc()
        .filter(|entry| entry.uncompressed_size <= SCAN_MAX_ENTRY_BYTES)
        .collect();
    toc.sort_by_key(|entry| entry.offset);
    let (mut found, mut unreadable, mut scanned) = (HashMap::new(), 0usize, 0usize);
    for entry in toc {
        if found.len() == wanted.len() {
            break;
        }
        scanned += 1;
        let prefix = match wad.read_prefix(entry.path_hash, SCAN_PREFIX_BYTES) {
            Ok(Some(prefix)) => prefix,
            Ok(None) => continue,
            Err(_) => {
                unreadable += 1;
                continue;
            }
        };
        if !is_prop(&prefix) {
            continue;
        }
        for class in &wanted {
            if found.contains_key(class) || !mentions_class(&prefix, *class) {
                continue;
            }
            match read_with_class(wad, entry.path_hash, *class) {
                Ok(Some(_)) => {
                    found.insert(*class, entry.path_hash);
                }
                Ok(None) => {}
                Err(_) => unreadable += 1,
            }
        }
    }
    info!(
        scanned,
        unreadable,
        found = found.len(),
        wanted = wanted.len(),
        "Global scanned for TFT catalog bins"
    );
    found
}

fn catalog_value(fields: &mut [Field], catalog: u32) -> Result<&mut Value, ClassicError> {
    field_mut(fields, catalog)
        .ok_or_else(|| ClassicError::Bin("TFT catalog object lost its catalogEntry".into()))
}

pub(super) fn swap_catalog_entries(
    prop: &mut PropFile,
    class: u32,
    donor_id: u32,
    target_id: u32,
) -> Result<Result<(), TftSkip>, ClassicError> {
    if donor_id == target_id {
        return Ok(Err(TftSkip::SameEntry));
    }
    let catalog = prop_key_hash(CATALOG_ENTRY_FIELD);
    let path = [catalog, prop_key_hash(ITEM_ID_FIELD)];
    let (mut donor, mut target) = (None, None);
    for (index, entry) in prop.entries.iter().enumerate() {
        if entry.class_hash != class {
            continue;
        }
        let Some(id) = field_value(&entry.body, &path)?.and_then(|v| v.as_u32()) else {
            continue;
        };
        if id == donor_id && donor.is_none() {
            donor = Some(index);
        } else if id == target_id && target.is_none() {
            target = Some(index);
        }
    }
    let Some(donor) = donor else {
        return Ok(Err(TftSkip::DonorItemMissing));
    };
    let Some(target) = target else {
        return Ok(Err(TftSkip::TargetItemMissing));
    };
    let body = |index: usize| {
        prop.entries
            .get(index)
            .map(|entry| entry.body.as_slice())
            .ok_or_else(|| ClassicError::Bin("TFT catalog object index out of range".into()))
    };
    let mut donor_fields = parse_fields(body(donor)?)?;
    let mut target_fields = parse_fields(body(target)?)?;
    if write_fields(&donor_fields)? != body(donor)?
        || write_fields(&target_fields)? != body(target)?
    {
        return Ok(Err(TftSkip::CatalogUnreadable));
    }
    std::mem::swap(
        catalog_value(&mut donor_fields, catalog)?,
        catalog_value(&mut target_fields, catalog)?,
    );
    for (index, fields) in [(donor, donor_fields), (target, target_fields)] {
        let entry = prop
            .entries
            .get_mut(index)
            .ok_or_else(|| ClassicError::Bin("TFT catalog object index out of range".into()))?;
        entry.body = write_fields(&fields)?;
    }
    Ok(Ok(()))
}

fn swapped_bin(
    global: &mut GlobalCatalog<'_>,
    bin: CatalogBin,
    swap: &TftSwap,
) -> Result<Result<(u64, Vec<u8>), TftSkip>, ClassicError> {
    let Some((hash, mut prop)) = global.locate(bin)? else {
        return Ok(Err(TftSkip::NoCatalogBin));
    };
    let class = prop_key_hash(bin.class);
    if let Err(skip) = swap_catalog_entries(&mut prop, class, swap.donor_id, swap.target_id)? {
        return Ok(Err(skip));
    }
    Ok(Ok((hash, serialize_prop_file(&prop)?)))
}

pub(super) fn apply_catalog_swap(
    global: &mut GlobalCatalog<'_>,
    partial_dir: &Path,
    category: TftCategory,
    swap: &TftSwap,
) -> Result<Result<usize, TftSkip>, ClassicError> {
    let Some(bin) = catalog_bin(category) else {
        return Ok(Err(TftSkip::NoCatalogBin));
    };
    let (hash, output) = match swapped_bin(global, bin, swap) {
        Ok(Ok(found)) => found,
        Ok(Err(skip)) => {
            warn!(
                ?category,
                donor_id = swap.donor_id,
                target_id = swap.target_id,
                reason = skip.as_str(),
                "TFT catalog swap skipped"
            );
            return Ok(Err(skip));
        }
        Err(error) => {
            warn!(?category, %error, "TFT catalog bin could not be read or rewritten; skipped");
            return Ok(Err(TftSkip::CatalogUnreadable));
        }
    };
    let dst = partial_dir
        .join("WAD")
        .join(GLOBAL_WAD)
        .join(format!("{hash:016x}.bin"));
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let bytes = output.len();
    std::fs::write(&dst, output)?;
    debug!(
        ?category,
        donor_id = swap.donor_id,
        target_id = swap.target_id,
        wad_hash = format!("{hash:016x}"),
        bytes,
        "TFT catalog entries exchanged"
    );
    Ok(Ok(bytes))
}
