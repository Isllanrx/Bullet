use crate::error::InjectError;
use bullet_wad::align::{MIN_SLOT_CSZ, SlotSpec, slots_from_wad};
use bullet_wad::hash::wad_path_hash;
use bullet_wad::{CompressionType, WadFile};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::UNIX_EPOCH;
use tracing::{debug, trace, warn};

const MAP_MOUNTS: [&str; 4] = ["map11", "map12", "map30", "map453"];

pub(super) static CACHE_WRITE_WARNED: AtomicBool = AtomicBool::new(false);

const MAX_CACHED_WADS: usize = 256;
const CACHE_MAGIC: &[u8; 4] = b"BWS1";
const CACHE_HEADER_LEN: usize = 4 + 8 + 16 + 4;
const CACHE_RECORD_LEN: usize = 8 + 8 + 4 + 4 + 8 + 1 + 1;

type CachedWadSlots = (u64, u128, Vec<HostSlot>);

static WAD_SLOTS_CACHE: std::sync::OnceLock<Mutex<HashMap<PathBuf, CachedWadSlots>>> =
    std::sync::OnceLock::new();

fn slot_cache() -> &'static Mutex<HashMap<PathBuf, CachedWadSlots>> {
    WAD_SLOTS_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn disk_cache_path(wad_path: &Path) -> Option<PathBuf> {
    let base = bullet_platform::paths::data_dir().ok()?;
    let key = wad_path_hash(&wad_path.to_string_lossy().to_ascii_lowercase());
    Some(
        base.join("cache")
            .join("wad_slots")
            .join(format!("{key:016x}.bin")),
    )
}

fn encode_disk_slots(len: u64, modified: u128, slots: &[HostSlot]) -> Vec<u8> {
    let mut out = Vec::with_capacity(CACHE_HEADER_LEN + slots.len() * CACHE_RECORD_LEN);
    out.extend_from_slice(CACHE_MAGIC);
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(&modified.to_le_bytes());
    out.extend_from_slice(&(slots.len() as u32).to_le_bytes());
    for slot in slots {
        out.extend_from_slice(&slot.path_hash.to_le_bytes());
        out.extend_from_slice(&slot.data_offset.to_le_bytes());
        out.extend_from_slice(&(slot.spec.csz as u32).to_le_bytes());
        out.extend_from_slice(&(slot.spec.usz as u32).to_le_bytes());
        out.extend_from_slice(&slot.spec.checksum.to_le_bytes());
        out.push(slot.spec.kind as u8);
        out.push(u8::from(slot.shared));
    }
    out
}

fn decode_disk_slots(
    bytes: &[u8],
    wad_path: &Path,
    expected_len: u64,
    expected_mod: u128,
) -> Option<Vec<HostSlot>> {
    if bytes.len() < CACHE_HEADER_LEN || &bytes[..4] != CACHE_MAGIC {
        return None;
    }
    let len = u64::from_le_bytes(bytes[4..12].try_into().ok()?);
    let modified = u128::from_le_bytes(bytes[12..28].try_into().ok()?);
    if len != expected_len || modified != expected_mod {
        return None;
    }
    let count = u32::from_le_bytes(bytes[28..32].try_into().ok()?) as usize;
    let body = bytes.get(CACHE_HEADER_LEN..)?;
    if body.len() != count.checked_mul(CACHE_RECORD_LEN)? {
        return None;
    }
    let mut slots = Vec::with_capacity(count);
    for rec in body.chunks_exact(CACHE_RECORD_LEN) {
        let path_hash = u64::from_le_bytes(rec[0..8].try_into().ok()?);
        let data_offset = u64::from_le_bytes(rec[8..16].try_into().ok()?);
        let csz = u32::from_le_bytes(rec[16..20].try_into().ok()?) as usize;
        let usz = u32::from_le_bytes(rec[20..24].try_into().ok()?) as usize;
        let checksum = u64::from_le_bytes(rec[24..32].try_into().ok()?);
        let kind = CompressionType::from_type_byte(rec[32]).ok()?;
        let shared = rec[33] != 0;
        slots.push(HostSlot {
            wad_path: wad_path.to_path_buf(),
            path_hash,
            data_offset,
            spec: SlotSpec {
                csz,
                usz,
                checksum,
                kind,
            },
            shared,
        });
    }
    Some(slots)
}

fn read_disk_cache(wad_path: &Path, len: u64, modified: u128) -> Option<Vec<HostSlot>> {
    let path = disk_cache_path(wad_path)?;
    let bytes = std::fs::read(path).ok()?;
    decode_disk_slots(&bytes, wad_path, len, modified)
}

fn write_disk_cache(wad_path: &Path, len: u64, modified: u128, slots: &[HostSlot]) {
    let Some(path) = disk_cache_path(wad_path) else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent); // ignore-ok: a missing folder surfaces as the write error below
    }
    let bytes = encode_disk_slots(len, modified, slots);
    let tmp = path.with_extension("tmp");
    let saved = std::fs::write(&tmp, &bytes).and_then(|()| {
        std::fs::rename(&tmp, &path).inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp); // ignore-ok: best-effort cleanup of temp cache file
        })
    });
    if let Err(e) = saved
        && !CACHE_WRITE_WARNED.swap(true, Ordering::Relaxed)
    {
        warn!(
            path = %path.display(),
            error = %e,
            "WAD slot cache not saved; game WAD tables are read again next start, later failures in this plan are not logged"
        );
    }
}

pub(super) fn wad_stamp(wad_path: &Path) -> Option<(u64, u128)> {
    let meta = std::fs::metadata(wad_path).ok()?;
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    Some((meta.len(), modified))
}

#[derive(Debug, Clone)]
pub struct HostSlot {
    pub wad_path: PathBuf,
    pub path_hash: u64,
    pub data_offset: u64,
    pub spec: SlotSpec,
    pub shared: bool,
}

impl HostSlot {
    #[must_use]
    pub fn key(&self) -> (PathBuf, u64) {
        (self.wad_path.clone(), self.data_offset)
    }

    #[must_use]
    pub fn placement(&self, chunk: Vec<u8>) -> super::plan::Placement {
        super::plan::Placement {
            wad_path: self.wad_path.clone(),
            data_offset: self.data_offset,
            checksum: self.spec.checksum,
            chunk,
        }
    }
}

pub type HostIndex = HashMap<String, Vec<HostSlot>>;

#[derive(Default)]
pub struct GameArchives(HashMap<PathBuf, Option<WadFile>>);

impl GameArchives {
    pub fn get(&mut self, path: &Path) -> Option<&WadFile> {
        let archive = self.0.entry(path.to_path_buf()).or_insert_with(|| {
            WadFile::open_toc_only(path)
                .inspect_err(|e| {
                    debug!(wad = %path.display(), error = %e, "Game archive not readable; its files are not looked up");
                })
                .ok()
        });
        archive.as_ref()
    }

    pub fn holds_unindexed_copy(&mut self, entry: &super::plan::ModEntry) -> bool {
        let Some(wad) = entry.game_wad.as_deref().and_then(|path| self.get(path)) else {
            return false;
        };
        wad.entry(entry.hash).is_some_and(|game| {
            game.compressed_size < MIN_SLOT_CSZ && game.uncompressed_size == entry.uncompressed_size
        }) && wad
            .read(entry.hash)
            .is_ok_and(|game| game.is_some() && game == entry.payload())
    }
}

const SHARED_WADS: [&str; 7] = [
    "Global.wad.client",
    "UI.wad.client",
    "Bootstrap.windows.wad.client",
    "Map11.wad.client",
    "Map12.wad.client",
    "Map30.wad.client",
    "Map453.wad.client",
];

pub fn scan_wad(wad_path: &Path) -> Result<Vec<HostSlot>, InjectError> {
    let stamp = wad_stamp(wad_path);
    if let Some((len, modified)) = stamp {
        if let Ok(guard) = slot_cache().lock()
            && let Some((c_len, c_mod, cached)) = guard.get(wad_path)
            && *c_len == len
            && *c_mod == modified
        {
            super::stats::record(|s| s.slot_mem_hits += 1);
            return Ok(cached.clone());
        }
        if let Some(cached) = read_disk_cache(wad_path, len, modified) {
            if let Ok(mut guard) = slot_cache().lock() {
                if guard.len() >= MAX_CACHED_WADS && !guard.contains_key(wad_path) {
                    guard.clear();
                }
                guard.insert(wad_path.to_path_buf(), (len, modified, cached.clone()));
            }
            super::stats::record(|s| s.slot_disk_hits += 1);
            return Ok(cached);
        }
    }
    super::stats::record(|s| s.toc_reads += 1);
    let wad = match WadFile::open_toc_only(wad_path) {
        Ok(w) => w,
        Err(e) => {
            super::stats::failed(super::stats::Failure::GameRead);
            debug!(wad = %wad_path.display(), error = %e, "WAD not scannable for host slots");
            return Ok(Vec::new());
        }
    };
    let slots = slots_from_wad(&wad)
        .into_iter()
        .map(|s| HostSlot {
            wad_path: wad_path.to_path_buf(),
            path_hash: s.path_hash,
            data_offset: s.data_offset,
            spec: s.spec,
            shared: s.shared,
        })
        .collect::<Vec<_>>();
    if let Some((len, modified)) = stamp {
        write_disk_cache(wad_path, len, modified, &slots);
        if let Ok(mut guard) = slot_cache().lock() {
            if guard.len() >= MAX_CACHED_WADS && !guard.contains_key(wad_path) {
                guard.clear();
            }
            guard.insert(wad_path.to_path_buf(), (len, modified, slots.clone()));
        }
    }
    trace!(wad = %wad_path.display(), slots = slots.len(), "WAD scanned for host slots");
    Ok(slots)
}

pub fn is_map_wad_path(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .map(bullet_wad::hash::mount_name)
        .is_some_and(|mount| MAP_MOUNTS.contains(&mount.as_str()))
}

pub fn map_copy_slots<'a>(
    hosts: &'a HostIndex,
    hash: u64,
    primary_wad: &Path,
    used: &HashSet<(PathBuf, u64)>,
) -> Vec<&'a HostSlot> {
    let mut out = Vec::new();
    for mount in MAP_MOUNTS {
        let Some(slots) = hosts.get(mount) else {
            continue;
        };
        for slot in slots {
            if slot.path_hash == hash
                && !slot.shared
                && slot.wad_path != primary_wad
                && !used.contains(&(slot.wad_path.clone(), slot.data_offset))
            {
                out.push(slot);
            }
        }
    }
    out
}

fn lends_slots(name: &str) -> bool {
    SHARED_WADS
        .iter()
        .any(|wad| name == bullet_wad::hash::mount_name(wad))
}

pub fn build(game_dir: &Path) -> Result<HostIndex, InjectError> {
    build_for(game_dir, &HashSet::new())
}

pub fn build_for(game_dir: &Path, wanted: &HashSet<PathBuf>) -> Result<HostIndex, InjectError> {
    let started = std::time::Instant::now();
    let game = crate::build::overlay_builder::get_or_index_game(game_dir)?;
    let wanted_champs: HashSet<String> = game
        .iter()
        .filter(|(_, w)| wanted.contains(&w.path))
        .filter(|(_, w)| {
            w.path
                .parent()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case("Champions"))
        })
        .map(|(name, _)| name.split('.').next().unwrap_or(name).to_owned())
        .collect();
    let mut index = HostIndex::new();
    let mut scanned = 0usize;
    for (name, game_wad) in game.iter() {
        let is_champ_locale = name
            .split_once('.')
            .is_some_and(|(base, _)| wanted_champs.contains(base));
        if !lends_slots(name) && !wanted.contains(&game_wad.path) && !is_champ_locale {
            continue;
        }
        scanned += 1;
        let slots = scan_wad(&game_wad.path)?;
        if !slots.is_empty() {
            index.insert(name.clone(), slots);
        }
    }
    super::stats::record(|s| s.wads_scanned += scanned as u64);
    debug!(
        wads = index.len(),
        scanned,
        of = game.len(),
        total_slots = index.values().map(|v| v.len()).sum::<usize>(),
        elapsed_ms = started.elapsed().as_millis(),
        "Host index built"
    );
    Ok(index)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_archives_that_lend_slots_match_the_game_index_keys() {
        for wad in SHARED_WADS {
            assert!(lends_slots(&bullet_wad::hash::mount_name(wad)));
            assert!(!lends_slots(wad));
        }
        assert!(!lends_slots("champions/missfortune"));
    }

    #[test]
    fn disk_slot_cache_roundtrips_and_rejects_stale_stamp() {
        let wad = Path::new("Global.wad.client");
        let slots = vec![HostSlot {
            wad_path: wad.to_path_buf(),
            path_hash: 0x1234_5678_9abc_def0,
            data_offset: 4096,
            spec: SlotSpec {
                csz: 1024,
                usz: 4096,
                checksum: 0xfedc_ba98_7654_3210,
                kind: CompressionType::Zstd,
            },
            shared: false,
        }];
        let encoded = encode_disk_slots(100_000, 999_999, &slots);
        let decoded = decode_disk_slots(&encoded, wad, 100_000, 999_999).expect("decode");
        assert_eq!(decoded.len(), 1);
        assert_eq!(decoded[0].path_hash, slots[0].path_hash);
        assert_eq!(decoded[0].spec, slots[0].spec);
        assert!(decode_disk_slots(&encoded, wad, 100_001, 999_999).is_none());
        assert!(decode_disk_slots(&encoded, wad, 100_000, 888_888).is_none());
    }
}
