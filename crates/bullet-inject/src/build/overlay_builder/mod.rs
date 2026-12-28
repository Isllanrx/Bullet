use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bullet_wad::hash::{mount_name, relative_path_hash, wad_path_hash};
use bullet_wad::prop::tree::{
    FieldShapes, record_field_shapes, record_text_fields, to_current_types,
};
use bullet_wad::prop::{is_prop, parse_prop_links};
use bullet_wad::wad::{CompressionType, WadFile};
use bullet_wad::writer::{
    WadWriter, WriteOutcome, WriterEntry, base_stamp_path, optimal_raw, optimal_stored, payload_is,
    prop_payload, whole_payload,
};
use tracing::{debug, info, warn};

use crate::error::InjectError;

const TFT_MOUNTS: [&str; 3] = ["map21", "map22", "companions"];

const BASE_STORE_DIR: &str = "overlay_base";

static GAME_COPY_LOCK: Mutex<()> = Mutex::new(());

pub const OVERLAY_BUILDER_REVISION: u32 = 17;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NativeBuild {
    pub wad_files: usize,

    pub written: usize,

    pub bytes: u64,

    pub removed: usize,

    pub stuck: usize,
    pub elapsed: Duration,
}

#[derive(Debug, Clone)]
pub struct GameWad {
    pub relpath: PathBuf,
    pub path: PathBuf,
    pub names: Vec<u64>,
}

impl GameWad {
    pub fn contains(&self, name: u64) -> bool {
        self.names.binary_search(&name).is_ok()
    }
}

type GameIndexMap = BTreeMap<String, GameWad>;

mod game_index;
mod groups;
mod index;
mod language;
mod map_materials;
mod merge;
mod mods;
mod report;
mod store;

use game_index::*;
pub use game_index::{
    ReadAhead, get_or_index_game, persist_game_index_in, prewarm_game_index, read_wads_ahead,
};
pub use groups::independent_groups;
use index::*;
use language::*;
use merge::*;
use mods::*;
pub use mods::{OverlayEntry, plan_entries};
use report::*;
use store::*;

#[must_use]
pub fn game_identity(game_dir: &Path) -> Option<u64> {
    let mut files = Vec::new();
    let unlisted = collect_game_wads(&game_dir.join("DATA").join("FINAL"), &mut files);
    if !unlisted.is_empty() || files.is_empty() {
        return None;
    }
    files.sort();
    Some(files_fingerprint(game_dir, &files))
}

#[derive(Debug, Clone)]
struct ModMount {
    file: PathBuf,
    entries: BTreeMap<u64, WriterEntry>,
    paths: BTreeMap<u64, String>,
}

#[derive(Debug)]
struct ModIndex {
    name: String,
    mounts: BTreeMap<String, ModMount>,
    left_out: Vec<LeftOut>,
}

struct OverlayWad {
    relpath: PathBuf,
    writer: WadWriter,
    paths: BTreeMap<u64, String>,
}

type Planned = (
    Arc<GameIndexMap>,
    BTreeMap<String, OverlayWad>,
    (Duration, Duration),
);

fn plan(
    game_dir: &Path,
    mods_dir: &Path,
    mods: &[String],
    cancel: &AtomicBool,
    merge: Merge,
) -> Result<Planned, InjectError> {
    let started = Instant::now();
    let cancelled = || cancel.load(Ordering::Relaxed);
    let stop = || InjectError::Cancelled;

    let game = get_or_index_game(game_dir)?;
    if game.is_empty() {
        return Err(InjectError::Overlay(format!(
            "not a valid game folder (no WAD under DATA/FINAL): {}",
            game_dir.display()
        )));
    }
    let blocked: HashSet<u64> = game
        .values()
        .map(|g| subchunk_toc_hash(&g.relpath))
        .collect();
    let indexed = started.elapsed();
    if cancelled() {
        return Err(stop());
    }

    let mut queue: Vec<ModIndex> = Vec::with_capacity(mods.len());
    let mut no_op: Vec<&str> = Vec::new();
    let mut nothing_left: Option<InjectError> = None;
    let (mut blocked_entries, mut conflicts) = (0usize, 0usize);
    for name in mods {
        let mut index = match index_mod(&mods_dir.join(name), name) {
            Ok(index) => index,
            Err(whole_mod) => {
                nothing_left.get_or_insert(report_left_out(name, &[whole_mod]));
                continue;
            }
        };
        for mount in index.mounts.values_mut() {
            let before = mount.entries.len();
            mount.entries.retain(|hash, _| !blocked.contains(hash));
            blocked_entries += before - mount.entries.len();
        }
        use_installed_language(&game, &mut index, cancel)?;
        let files = index.mounts.iter_mut();
        let files = files.map(|(name, m)| (name, &mut m.entries, &mut m.paths));
        super::old_textures::convert(&game, name, files, cancel)?;
        let files = index
            .mounts
            .iter_mut()
            .map(|(name, m)| (name, &mut m.entries));
        super::old_sounds::convert(&game, name, files, cancel)?;
        let files = index
            .mounts
            .iter_mut()
            .map(|(name, m)| (name, &mut m.entries));
        super::loading_cards::convert(&game, name, files, cancel)?;
        drop_unplaced_mounts(&game, &mut index);
        if !index.left_out.is_empty() {
            nothing_left.get_or_insert(report_left_out(name, &index.left_out));
        } else if index.mounts.is_empty() {
            no_op.push(name);
        }
        if index.mounts.is_empty() {
            continue;
        }
        conflicts += resolve_inside(&mut index);
        for older in &mut queue {
            conflicts += resolve_against(older, &index);
        }
        queue.push(index);
        if cancelled() {
            return Err(stop());
        }
    }

    for index in &mut queue {
        retype_stale_bins(&game, index)?;
    }
    map_materials::complete_map_materials(&game, &mut queue, cancel)?;

    let mut overlay: BTreeMap<String, OverlayWad> = BTreeMap::new();
    let mut mounts = MountRoles::default();
    for index in &queue {
        if !add_overlay_mod(&game, index, &mut overlay, &mut mounts, merge, cancel)? {
            no_op.push(&index.name);
        }
        if cancelled() {
            return Err(stop());
        }
    }
    if overlay.is_empty()
        && let Some(error) = nothing_left
    {
        return Err(error);
    }
    if !no_op.is_empty() {
        warn!(
            mods = ?no_op,
            "Mods with nothing that differs from the game were skipped; they change nothing this match"
        );
    }
    if blocked_entries > 0 {
        debug!(
            blocked_entries,
            "Mod entries that would replace a game SubChunkTOC were left out"
        );
    }
    if conflicts > 0 {
        info!(
            mods = ?mods,
            conflicts,
            "Mods replace the same entries; the mod later in the list wins"
        );
    }
    if merge == Merge::Overlay {
        log_shared_copies(&game, &mounts, mods);
    } else if !mounts.shared.is_empty() {
        debug!(
            mods = ?mods,
            shared_wads = mounts.shared.len(),
            "Game WADs that share entries with the mods take those entries too"
        );
    }
    if mounts.identical > 0 {
        debug!(
            mods = ?mods,
            identical = mounts.identical,
            "Mod entries identical to the game were dropped as no-ops (H3, #165)"
        );
    }

    let mods_time = started.elapsed().saturating_sub(indexed);
    Ok((game, overlay, (indexed, mods_time)))
}

pub fn build(
    game_dir: &Path,
    mods_dir: &Path,
    overlay_dir: &Path,
    mods: &[String],
    cancel: &AtomicBool,
) -> Result<NativeBuild, InjectError> {
    let started = Instant::now();
    let (game, overlay, (indexed, mods_time)) =
        plan(game_dir, mods_dir, mods, cancel, Merge::Overlay)?;
    let cancelled = || cancel.load(Ordering::Relaxed);
    let stop = || InjectError::Cancelled;

    let base_store = base_store_for(overlay_dir);
    let revision = OVERLAY_BUILDER_REVISION.to_string();
    let lock_started = Instant::now();
    let _copies = GAME_COPY_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let lock_wait_ms = lock_started.elapsed().as_millis();
    let (mut written, mut bytes) = (0usize, 0u64);
    let mut manifest = Vec::with_capacity(overlay.len());
    let mut header_mismatch = 0usize;
    for (name, wad) in &overlay {
        let out = overlay_dir.join(&wad.relpath);
        let failed = |e: bullet_wad::error::WadError| match e {
            bullet_wad::error::WadError::Cancelled => stop(),
            other => InjectError::Overlay(format!("could not write '{}': {other}", out.display())),
        };
        if let Some(store) = &base_store {
            restore_base(&store.join(&wad.relpath), &out);
        }
        let (outcome, mode) = match wad
            .writer
            .write_over_game_copy(&out, &revision, &cancelled)
            .map_err(failed)?
        {
            Some(outcome) => (outcome, "game copy + appended entries"),
            None => (
                wad.writer.write_to_file(&out, &cancelled).map_err(failed)?,
                "full rewrite",
            ),
        };
        if matches!(outcome, WriteOutcome::Written { .. }) {
            written += 1;
        }
        bytes += outcome.bytes();
        let (record, header_matches) =
            log_overlay_wad(game.get(name), name, wad, outcome, mode, &out);
        header_mismatch += usize::from(!header_matches);
        manifest.push(record);
    }
    write_overlay_manifest(overlay_dir, mods, &manifest);

    let keep: HashSet<&str> = overlay.keys().map(String::as_str).collect();
    let strays = remove_strays(overlay_dir, &keep, base_store.as_deref());

    let build = NativeBuild {
        wad_files: overlay.len(),
        written,
        bytes,
        removed: strays.removed,
        stuck: strays.stuck + strays.unlisted,
        elapsed: started.elapsed(),
    };
    info!(
        mods = ?mods,
        wad_files = build.wad_files,
        written = build.written,
        overlay_bytes = build.bytes,
        removed = build.removed,
        stuck = build.stuck,
        header_mismatch,
        game_index_ms = indexed.as_millis(),
        mods_ms = mods_time.as_millis(),
        lock_wait_ms,
        elapsed_ms = build.elapsed.as_millis(),
        "Native overlay built"
    );
    Ok(build)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod store_tests;

#[cfg(test)]
mod mods_tests;
