use super::*;
use crate::build::wadalign::stats::{self, Step};
use bullet_wad::{is_skn, submesh_names};

const SKIN_SLOTS: u32 = 256;
const EXTRA_SKINS: usize = 24;
const SKINS_WITHOUT_GAIN: usize = 3;

pub(super) fn retype_stale_bins(
    game: &GameIndexMap,
    index: &mut ModIndex,
) -> Result<(), InjectError> {
    let (mut unchecked, mut first_error) = (0usize, None);
    for (mount, mod_mount) in &mut index.mounts {
        let bins: Vec<(u64, Vec<u8>)> = mod_mount
            .entries
            .iter()
            .filter_map(|(hash, entry)| prop_payload(entry).map(|bytes| (*hash, bytes)))
            .collect();
        if bins.is_empty() {
            continue;
        }
        let by_content = || game.get_key_value(&find_by_overlap(game, &mod_mount.entries)?);
        let Some((name, game_wad)) = game.get_key_value(mount).or_else(by_content) else {
            continue;
        };
        let mut wanted = HashSet::new();
        for (_, bytes) in &bins {
            if let Err(e) = record_text_fields(bytes, &mut wanted) {
                debug!(mod_name = %index.name, mount = %mount, error = %e, "A mod bin does not read; its fields are not looked for in the game");
            }
        }
        let shapes = game_field_shapes(game_wad, name, bins.iter().map(|(hash, _)| *hash), &wanted)
            .map_err(|e| {
                InjectError::Overlay(format!(
                    "could not read the game's property types from '{}': {e}",
                    game_wad.path.display()
                ))
            })?;
        let parts: Vec<String> = mod_mount
            .entries
            .values()
            .filter(|entry| payload_is(entry, is_skn))
            .filter_map(whole_payload)
            .flat_map(|mesh| submesh_names(&mesh))
            .collect();
        let mut retyped = 0;
        for (hash, bytes) in bins {
            match to_current_types(&bytes, &shapes, &parts) {
                Ok(Some((fixed, count))) => {
                    let entry = optimal_raw(fixed).map_err(|e| {
                        InjectError::Overlay(format!("could not repack a retyped bin: {e}"))
                    })?;
                    mod_mount.entries.insert(hash, entry);
                    retyped += count;
                }
                Ok(None) => {}
                Err(e) => {
                    tracing::trace!(mod_name = %index.name, mount = %mount, path_hash = format!("{hash:016x}"), error = %e, "Mod bin not checked against the game's property types");
                    unchecked += 1;
                    first_error.get_or_insert_with(|| format!("{mount} {hash:016x}: {e}"));
                }
            }
        }
        if retyped > 0 {
            info!(
                mod_name = %index.name,
                mount = %mount,
                properties = retyped,
                "Mod properties of an older type were converted to the types the game now expects"
            );
        }
    }
    if unchecked > 0 {
        warn!(
            mod_name = %index.name,
            unchecked,
            first_error = first_error.as_deref().unwrap_or_default(),
            "Mod bins could not be checked against the game's property types; they are merged as they are"
        );
    }
    Ok(())
}

pub(super) fn game_field_shapes(
    game_wad: &GameWad,
    mount: &str,
    mod_bins: impl Iterator<Item = u64>,
    wanted: &HashSet<(u32, u32)>,
) -> Result<FieldShapes, bullet_wad::error::WadError> {
    let wad = WadFile::open(&game_wad.path)?;
    let mut shapes = FieldShapes::default();
    let mut seen = HashSet::new();
    let graph = wad_path_hash(&format!("data/characters/{mount}/animations/skin0.bin"));
    learn_shapes(
        &wad,
        mod_bins.chain([graph]).collect(),
        &mut seen,
        &mut shapes,
    )?;
    let newest_skins = (1..SKIN_SLOTS)
        .rev()
        .map(|slot| wad_path_hash(&format!("data/characters/{mount}/skins/skin{slot}.bin")))
        .filter(|skin| game_wad.contains(*skin))
        .take(EXTRA_SKINS);
    let unknown = |shapes: &FieldShapes| wanted.iter().filter(|f| !shapes.knows(f)).count();
    let (mut missing, mut without_gain) = (unknown(&shapes), 0usize);
    for skin in newest_skins {
        if missing == 0 || without_gain == SKINS_WITHOUT_GAIN {
            break;
        }
        if let Err(e) = learn_shapes(&wad, vec![skin], &mut seen, &mut shapes)
            && stats::failed(stats::Failure::GameRead)
        {
            debug!(wad = %game_wad.path.display(), path_hash = format!("{skin:016x}"), error = %e, "A skin the mod does not replace is unreadable; its property types are not learned");
        }
        let left = unknown(&shapes);
        without_gain = if left < missing { 0 } else { without_gain + 1 };
        missing = left;
    }
    Ok(shapes)
}

fn learn_shapes(
    wad: &WadFile,
    mut pending: Vec<u64>,
    seen: &mut HashSet<u64>,
    shapes: &mut FieldShapes,
) -> Result<(), bullet_wad::error::WadError> {
    while let Some(hash) = pending.pop() {
        if !seen.insert(hash) {
            continue;
        }
        let Some(data) = wad.read(hash)? else {
            continue;
        };
        if !is_prop(&data) {
            continue;
        }
        record_field_shapes(&data, shapes)?;
        pending.extend(
            parse_prop_links(&data)?
                .iter()
                .map(|link| wad_path_hash(link)),
        );
    }
    Ok(())
}

pub(super) fn is_tft_mount(name: &str) -> bool {
    name.starts_with("tft") || TFT_MOUNTS.contains(&name)
}

pub(super) fn resolve_inside(index: &mut ModIndex) -> usize {
    let mut conflicts = 0usize;
    let names: Vec<String> = index.mounts.keys().cloned().collect();
    for a in &names {
        for b in &names {
            if a == b {
                continue;
            }
            let Some(source) = index.mounts.get(b).map(|m| m.entries.clone()) else {
                continue;
            };
            if let Some(target) = index.mounts.get_mut(a) {
                conflicts += overwrite_shared(&mut target.entries, &source, &index.name);
            }
        }
    }
    conflicts
}

pub(super) fn resolve_against(older: &mut ModIndex, newer: &ModIndex) -> usize {
    let mut conflicts = 0usize;
    for mount in older.mounts.values_mut() {
        for other in newer.mounts.values() {
            conflicts += overwrite_shared(&mut mount.entries, &other.entries, &newer.name);
        }
    }
    conflicts
}

pub(super) fn decoded_mod_entry(entry: &WriterEntry) -> Option<Vec<u8>> {
    let bytes = match &entry.payload {
        bullet_wad::writer::Payload::Memory(bytes) => bytes,

        bullet_wad::writer::Payload::File { .. } => return None,
    };
    match CompressionType::from_type_byte(entry.kind) {
        Ok(CompressionType::Raw | CompressionType::Redirection) => Some(bytes.to_vec()),
        Ok(CompressionType::Zstd) => {
            bullet_wad::writer::decode_zstd_bounded(bytes, entry.uncompressed_size)
        }
        _ => None,
    }
}

pub(super) fn drop_entries_identical_to_game(
    game: &BTreeMap<String, GameWad>,
    base_name: &str,
    entries: &BTreeMap<u64, WriterEntry>,
) -> (BTreeMap<u64, WriterEntry>, BTreeMap<u64, u64>) {
    let mut game_checksums = BTreeMap::new();
    let Some(base) = game.get(base_name) else {
        return (entries.clone(), game_checksums);
    };
    let base_wad = match WadFile::open(&base.path) {
        Ok(wad) => wad,
        Err(e) => {
            stats::failed(stats::Failure::GameRead);
            warn!(wad = %base.path.display(), error = %e, "Game WAD unreadable; mod entries are not compared against it");
            return (entries.clone(), game_checksums);
        }
    };
    let different = entries
        .iter()
        .filter(|(hash, entry)| {
            let same_size = base_wad.entry(**hash).filter(|game| {
                base.contains(**hash) && game.uncompressed_size as u64 == entry.uncompressed_size
            });
            let Some(game_entry) = same_size else {
                return true;
            };
            let identical = base_wad
                .read(**hash)
                .unwrap_or_else(|e| {
                    if stats::failed(stats::Failure::GameRead) {
                        warn!(wad = %base.path.display(), error = %e, "A game entry could not be read; the mod's copy of it is used without comparing");
                    }
                    None
                })
                .is_some_and(|game_bytes| {
                    decoded_mod_entry(entry).is_some_and(|mod_bytes| mod_bytes == game_bytes)
                });
            if identical {
                game_checksums.insert(**hash, game_entry.checksum);
            }
            !identical
        })
        .map(|(hash, entry)| (*hash, entry.clone()))
        .collect();
    (different, game_checksums)
}

pub struct OverlayEntry {
    pub wad_relpath: PathBuf,
    pub path_hash: u64,
    pub path: Option<String>,
    pub data: Vec<u8>,
    pub kind: u8,
    pub uncompressed_size: u64,
    pub checksum: u64,
}

impl OverlayEntry {
    #[must_use]
    pub fn decoded(&self) -> Option<Vec<u8>> {
        match CompressionType::from_type_byte(self.kind) {
            Ok(CompressionType::Raw) => Some(self.data.clone()),
            Ok(CompressionType::Zstd) => {
                bullet_wad::writer::decode_zstd_bounded(&self.data, self.uncompressed_size)
            }
            _ => None,
        }
    }
}

pub fn plan_entries(
    game_dir: &Path,
    mods_dir: &Path,
    mods: &[String],
    cancel: &AtomicBool,
) -> Result<Vec<OverlayEntry>, InjectError> {
    let (_, overlay, (indexed, mods_time)) =
        plan(game_dir, mods_dir, mods, cancel, Merge::EntriesOnly)?;
    stats::add_time(Step::GameIndex, indexed);
    stats::add_time(Step::Mods, mods_time);
    let mut out = Vec::new();
    for wad in overlay.values() {
        for (path_hash, entry) in wad.writer.inserted() {
            let data = wad.writer.entry_bytes(entry).map_err(|e| {
                InjectError::Overlay(format!("overlay entry {path_hash:016x}: {e}"))
            })?;
            out.push(OverlayEntry {
                wad_relpath: wad.relpath.clone(),
                path_hash,
                path: wad.paths.get(&path_hash).cloned(),
                data,
                kind: entry.kind,
                uncompressed_size: entry.uncompressed_size,
                checksum: entry.checksum,
            });
        }
    }
    Ok(out)
}

pub(super) fn find_by_overlap(
    game: &BTreeMap<String, GameWad>,
    entries: &BTreeMap<u64, WriterEntry>,
) -> Option<String> {
    let mut best: Option<(&String, usize)> = None;
    for (name, wad) in game {
        let count = entries.keys().filter(|hash| wad.contains(**hash)).count();
        if count > best.map_or(0, |(_, c)| c) {
            best = Some((name, count));
        }
    }
    best.map(|(name, _)| name.clone())
}
