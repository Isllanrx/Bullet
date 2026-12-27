use super::wanted::{Archive, BinRefs};
use crate::build::wadalign::plan::ModEntry;
use crate::build::wadalign::stats::{self, Failure};
use crate::error::InjectError;
use bullet_wad::align::holds_patch;
use bullet_wad::hash::{content_checksum, mount_name, wad_path_hash};
use bullet_wad::wad::CompressionType;
use bullet_wad::{WadEntry, WadFile};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use tracing::warn;

const SKIN_NUMBERS: u32 = 1000;

pub(super) struct Carrier {
    pub entry: ModEntry,
    pub names: BTreeSet<u64>,
}

#[derive(Default)]
pub(super) struct Found {
    pub carriers: Vec<Carrier>,
    pub wanted: BTreeSet<u64>,
    pub in_root_bin: BTreeSet<u64>,
    pub paths: HashMap<u64, String>,
    pub reads: u64,
}

struct Walk<'a> {
    wad: WadFile,
    files: BTreeSet<u64>,
    mod_bins: &'a HashMap<u64, BinRefs>,
    cancel: &'a AtomicBool,
    skins: BTreeMap<String, BTreeSet<u32>>,
    units: BTreeSet<String>,
    words: HashSet<String>,
    seen: HashSet<u64>,
    found: &'a mut Found,
}

type Wave = Vec<(u64, String)>;

fn read_failed(archive: &Path, error: &dyn std::fmt::Display) {
    if stats::failed(Failure::GameRead) {
        warn!(
            archive = %archive.display(),
            error = %error,
            "Game archive not readable while looking for the BINs that name the mod's files; those files keep the game's version, later failures are only counted"
        );
    }
}

fn skin_bin(unit: &str, number: u32) -> String {
    format!("data/characters/{unit}/skins/skin{number}.bin")
}

fn is_root_bin(path: &str) -> bool {
    path.strip_prefix("data/characters/")
        .and_then(|rest| rest.strip_suffix(".bin"))
        .and_then(|rest| rest.split_once('/'))
        .is_some_and(|(folder, file)| folder == file)
}

fn skin_of(path: &str) -> Option<(String, Option<u32>)> {
    let lower = path.to_ascii_lowercase();
    let (_, rest) = lower.split_once("/characters/")?;
    let mut parts = rest.split('/');
    let unit = parts.next()?.to_owned();
    let number = parts
        .next()
        .filter(|folder| *folder == "skins")
        .and_then(|_| parts.next()?.strip_prefix("skin"))
        .and_then(|digits| digits.trim_end_matches(".bin").parse().ok());
    Some((unit, number))
}

fn decoded(wad: &WadFile, entry: &WadEntry) -> Result<Vec<u8>, String> {
    let raw = wad.read_raw(entry).map_err(|e| e.to_string())?;
    if entry.compression == CompressionType::Zstd && holds_patch(&raw) {
        return Err("the chunk still holds an earlier patch".to_owned());
    }
    let payload = match entry.compression {
        CompressionType::Raw => raw,
        _ => zstd::decode_all(&raw[..]).map_err(|e| e.to_string())?,
    };
    if payload.len() != entry.uncompressed_size {
        return Err(format!(
            "{} bytes decoded, {} declared",
            payload.len(),
            entry.uncompressed_size
        ));
    }
    Ok(payload)
}

impl Walk<'_> {
    fn load(&mut self, hash: u64) -> Option<Vec<u8>> {
        let entry = self.wad.entry(hash)?;
        self.found.reads += 1;
        match decoded(&self.wad, entry) {
            Ok(payload) => Some(payload),
            Err(e) => {
                read_failed(self.wad.path(), &e);
                None
            }
        }
    }

    fn follow(&mut self, mut wave: Wave) -> Result<(), InjectError> {
        while !wave.is_empty() {
            wave.retain(|(hash, _)| {
                (self.wad.contains(*hash) || self.mod_bins.contains_key(hash))
                    && self.seen.insert(*hash)
            });
            wave.sort_by_key(|(hash, _)| self.wad.entry(*hash).map(|entry| entry.offset));
            let mut next = Wave::new();
            for (hash, path) in wave {
                if self.cancel.load(Ordering::Relaxed) {
                    return Err(InjectError::Cancelled);
                }
                if let Some(refs) = self.mod_bins.get(&hash) {
                    self.targets(refs, &mut next);
                } else if let Some(payload) = self.load(hash)
                    && let Some(refs) = BinRefs::of(&payload)
                {
                    self.targets(&refs, &mut next);
                    self.keep(hash, path, payload, &refs);
                }
            }
            wave = next;
        }
        Ok(())
    }

    fn targets(&mut self, refs: &BinRefs, next: &mut Wave) {
        for link in &refs.links {
            next.push((wad_path_hash(link), link.to_ascii_lowercase()));
        }
        for text in refs.texts() {
            let lower = text.to_ascii_lowercase();
            if lower.starts_with("maps/mapgeometry/") {
                let materials = format!("data/{lower}.materials.bin");
                next.push((wad_path_hash(&materials), materials));
            }
            for word in lower.split(|c: char| !c.is_ascii_alphanumeric() && c != '_') {
                if !word.is_empty() && !self.words.contains(word) {
                    self.words.insert(word.to_owned());
                    self.unit(word, next);
                }
            }
        }
    }

    fn unit(&mut self, name: &str, next: &mut Wave) {
        let first = skin_bin(name, 0);
        let hash = wad_path_hash(&first);
        if !self.wad.contains(hash) || !self.units.insert(name.to_owned()) {
            return;
        }
        next.push((hash, first));
        for number in self.skins.remove(name).unwrap_or_default() {
            let path = skin_bin(name, number);
            next.push((wad_path_hash(&path), path));
        }
        if !self.mod_bins.is_empty() {
            next.extend(
                (1..SKIN_NUMBERS)
                    .map(|number| skin_bin(name, number))
                    .map(|path| (wad_path_hash(&path), path))
                    .filter(|(hash, _)| self.mod_bins.contains_key(hash)),
            );
        }
    }

    fn keep(&mut self, hash: u64, path: String, payload: Vec<u8>, refs: &BinRefs) {
        let names: BTreeSet<u64> = refs
            .names()
            .filter(|name| self.files.contains(name))
            .collect();
        if names.is_empty() {
            return;
        }
        for text in refs.texts() {
            let name = wad_path_hash(text);
            if names.contains(&name) {
                self.found.paths.entry(name).or_insert_with(|| text.clone());
            }
        }
        if is_root_bin(&path) {
            self.found.in_root_bin.extend(names);
            return;
        }
        if let Some(known) = self
            .found
            .carriers
            .iter_mut()
            .find(|c| c.entry.hash == hash)
        {
            known.names.extend(names);
            return;
        }
        self.found.carriers.push(Carrier {
            entry: ModEntry {
                path,
                hash,
                game_wad: Some(self.wad.path().to_path_buf()),
                checksum: content_checksum(&payload),
                uncompressed_size: payload.len(),
                data: payload,
                compression: CompressionType::Raw,
            },
            names,
        });
    }

    fn other_skins(&self) -> Wave {
        self.units
            .iter()
            .flat_map(|unit| (1..SKIN_NUMBERS).map(|number| skin_bin(unit, number)))
            .map(|path| (wad_path_hash(&path), path))
            .collect()
    }
}

fn files_in_game(main: &WadFile, archive: &Archive) -> BTreeSet<u64> {
    let mut files: BTreeSet<u64> = BTreeSet::new();
    for mount in &archive.mounts {
        let mut add = |wad: &WadFile| {
            files.extend(archive.files.iter().filter(|hash| wad.contains(**hash)));
        };
        if mount == main.path() {
            add(main);
            continue;
        }
        match WadFile::open_toc_only(mount) {
            Ok(wad) => add(&wad),
            Err(e) => read_failed(mount, &e),
        }
    }
    files
}

pub(super) fn search(
    path: &Path,
    archive: &Archive,
    mod_bins: &HashMap<u64, BinRefs>,
    entries: &[ModEntry],
    found: &mut Found,
    cancel: &AtomicBool,
) -> Result<(), InjectError> {
    let wad = match WadFile::open_toc_only(path) {
        Ok(wad) => wad,
        Err(e) => {
            read_failed(path, &e);
            return Ok(());
        }
    };
    let files = files_in_game(&wad, archive);
    if files.is_empty() {
        return Ok(());
    }
    found.wanted.extend(&files);
    let mount = path
        .file_name()
        .and_then(|name| name.to_str())
        .map(mount_name)
        .unwrap_or_default();
    let mut skins: BTreeMap<String, BTreeSet<u32>> = BTreeMap::new();
    skins.entry(mount.clone()).or_default();
    for entry in entries.iter().filter(|entry| files.contains(&entry.hash)) {
        if let Some((unit, number)) = skin_of(&entry.path) {
            skins.entry(unit).or_default().extend(number);
        }
    }
    let units: Vec<String> = skins.keys().cloned().collect();
    let carried_before = found.carriers.len();
    let mut walk = Walk {
        wad,
        files,
        mod_bins,
        cancel,
        skins,
        units: BTreeSet::new(),
        words: HashSet::new(),
        seen: HashSet::new(),
        found,
    };
    let map = format!("data/maps/shipping/{mount}/{mount}.bin");
    let mut starts = vec![(wad_path_hash(&map), map)];
    for unit in units {
        walk.unit(&unit, &mut starts);
    }
    walk.follow(starts)?;

    let mut named = walk.found.in_root_bin.clone();
    for carrier in &walk.found.carriers[carried_before..] {
        named.extend(&carrier.names);
    }
    walk.files.retain(|hash| !named.contains(hash));
    if !walk.files.is_empty() {
        let others = walk.other_skins();
        walk.follow(others)?;
    }
    Ok(())
}
