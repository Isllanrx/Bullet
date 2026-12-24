use crate::build::wadalign::host_index::HostIndex;
use crate::build::wadalign::plan::ModEntry;
use crate::build::wadalign::{skin0, stats};
use bullet_wad::hash::wad_path_hash;
use bullet_wad::prop::{entry_references, is_prop, parse_prop_file};
use bullet_wad::wad::CompressionType;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};

const MAX_ARCHIVES_OF_A_FILE: usize = 4;

#[derive(Debug, Default)]
pub(super) struct BinRefs {
    pub links: Vec<String>,
    pub files: Vec<u64>,
    pub strings: Vec<String>,
}

impl BinRefs {
    pub fn of(payload: &[u8]) -> Option<Self> {
        let file = stats::parsed(parse_prop_file(payload))?;
        let mut refs = Self {
            links: file.links,
            ..Self::default()
        };
        for object in &file.entries {
            let (files, strings) = stats::parsed(entry_references(&object.body))?;
            refs.files.extend(files);
            refs.strings.extend(
                strings
                    .iter()
                    .map(|text| String::from_utf8_lossy(text).into_owned()),
            );
        }
        Some(refs)
    }

    pub fn texts(&self) -> impl Iterator<Item = &String> {
        self.links.iter().chain(&self.strings)
    }

    pub fn names(&self) -> impl Iterator<Item = u64> + '_ {
        let texts = self.texts().map(|text| wad_path_hash(text));
        self.files.iter().copied().chain(texts)
    }
}

pub(super) fn is_bin(entry: &ModEntry) -> bool {
    let mut head = [0u8; 4];
    match entry.compression {
        CompressionType::Raw => is_prop(&entry.data),
        CompressionType::Zstd | CompressionType::ZstdChunked => zstd::Decoder::new(&entry.data[..])
            .and_then(|mut decoder| decoder.read_exact(&mut head))
            .is_ok_and(|()| is_prop(&head)),
        _ => false,
    }
}

#[derive(Debug, Default)]
pub(super) struct Wanted {
    pub archives: BTreeMap<PathBuf, Archive>,
    pub mod_bins: HashMap<u64, BinRefs>,
}

#[derive(Debug, Default)]
pub(super) struct Archive {
    pub mounts: BTreeSet<PathBuf>,
    pub files: BTreeSet<u64>,
}

fn main_archive(mount: &Path) -> Option<PathBuf> {
    let name = mount.file_name()?.to_str()?;
    let is_searched = mount.ancestors().skip(1).take(2).any(|folder| {
        folder.file_name().is_some_and(|name| {
            name.eq_ignore_ascii_case("Champions") || name.eq_ignore_ascii_case("Maps")
        })
    });
    let stem = name.split('.').next()?;
    is_searched.then(|| mount.with_file_name(format!("{stem}.wad.client")))
}

fn has_own_slot(hosts: &HostIndex, hash: u64) -> bool {
    hosts
        .values()
        .flatten()
        .any(|slot| slot.path_hash == hash && !slot.shared)
}

impl Wanted {
    pub fn of(hosts: &HostIndex, entries: &[ModEntry], overflow: &[usize]) -> Self {
        let mut asked: Vec<(&ModEntry, PathBuf)> = overflow
            .iter()
            .filter_map(|&index| entries.get(index))
            .filter(|entry| skin0::skin0_path_of(entry).is_none())
            .filter_map(|entry| Some((entry, main_archive(entry.game_wad.as_deref()?)?)))
            .filter(|(entry, _)| !is_bin(entry) || !has_own_slot(hosts, entry.hash))
            .collect();
        if asked.is_empty() {
            return Self::default();
        }
        let mod_bins: HashMap<u64, BinRefs> = entries
            .iter()
            .filter(|entry| is_bin(entry))
            .map(|entry| {
                let refs = entry.payload().and_then(|payload| BinRefs::of(&payload));
                (entry.hash, refs.unwrap_or_default())
            })
            .collect();
        let named: HashSet<u64> = mod_bins.values().flat_map(BinRefs::names).collect();
        asked.retain(|(entry, _)| !named.contains(&entry.hash));

        let mut replaced: HashMap<PathBuf, usize> = HashMap::new();
        for entry in entries {
            if let Some(archive) = entry.game_wad.as_deref().and_then(main_archive) {
                *replaced.entry(archive).or_default() += 1;
            }
        }
        let mut holders: BTreeMap<u64, BTreeMap<PathBuf, PathBuf>> = BTreeMap::new();
        for (entry, archive) in asked {
            if let Some(mount) = &entry.game_wad {
                let of_file = holders.entry(entry.hash).or_default();
                of_file.insert(mount.clone(), archive);
            }
        }
        let mut archives: BTreeMap<PathBuf, Archive> = BTreeMap::new();
        for (hash, mounts) in holders {
            let most = mounts.values().filter_map(|a| replaced.get(a)).max();
            let chosen: Vec<(PathBuf, PathBuf)> = mounts
                .iter()
                .filter(|(_, archive)| replaced.get(*archive) == most)
                .map(|(mount, archive)| (mount.clone(), archive.clone()))
                .collect();
            if chosen.len() > MAX_ARCHIVES_OF_A_FILE {
                continue;
            }
            for (mount, archive) in chosen {
                let found = archives.entry(archive).or_default();
                found.mounts.insert(mount);
                found.files.insert(hash);
            }
        }
        Self { archives, mod_bins }
    }
}
