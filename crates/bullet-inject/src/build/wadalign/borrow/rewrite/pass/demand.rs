use super::super::stage::collect_bin_references;
use crate::build::wadalign::borrow::freed::reachable;
use crate::build::wadalign::host_index::HostIndex;
use crate::build::wadalign::plan::ModEntry;
use crate::build::wadalign::skin0;
use bullet_wad::WadFile;
use bullet_wad::hash::wad_path_hash;
use bullet_wad::prop::is_prop;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;
use tracing::debug;

const LAST_SKIN: u32 = 999;

pub struct Demand {
    pub skin0: Option<usize>,
    pub borrowable: [Vec<usize>; 2],
    pub deferred_bins: Vec<usize>,
    pub other_skins: HashSet<usize>,
    pub unreferenced: HashSet<u64>,
    pub is_bin: Vec<bool>,
    pub named: HashSet<u64>,
    pub named_lower: HashSet<String>,
    own_slots: HashSet<u64>,
}

struct GameFiles<'a> {
    listed: HashSet<u64>,
    archives: HashMap<&'a Path, Option<WadFile>>,
}

impl<'a> GameFiles<'a> {
    fn holds(&mut self, entry: &'a ModEntry) -> bool {
        if self.listed.contains(&entry.hash) {
            return true;
        }
        let Some(path) = entry.game_wad.as_deref() else {
            return false;
        };
        let archive = self.archives.entry(path).or_insert_with(|| {
            WadFile::open_toc_only(path)
                .inspect_err(|e| {
                    debug!(wad = %path.display(), error = %e, "Game archive not readable; its files are not looked up");
                })
                .ok()
        });
        archive.as_ref().is_some_and(|wad| wad.contains(entry.hash))
    }
}

fn bins_of_other_skins(entries: &[ModEntry], named_lower: &HashSet<String>) -> HashSet<u64> {
    let held: HashSet<u64> = entries.iter().map(|e| e.hash).collect();
    let archives: BTreeSet<&Path> = entries
        .iter()
        .filter_map(|e| e.game_wad.as_deref())
        .collect();
    let characters: BTreeSet<String> = archives
        .into_iter()
        .filter_map(skin0::champion_of)
        .chain(named_lower.iter().filter_map(|name| {
            let (_, rest) = name.split_once("characters/")?;
            rest.split_once('/')
                .map(|(character, _)| character.to_owned())
        }))
        .collect();
    let bin = |character: &str, skin: u32| {
        wad_path_hash(&format!("data/characters/{character}/skins/skin{skin}.bin"))
    };
    characters
        .iter()
        .filter(|character| held.contains(&bin(character, 0)))
        .flat_map(|character| (1..=LAST_SKIN).map(move |skin| bin(character, skin)))
        .filter(|hash| held.contains(hash))
        .collect()
}

impl Demand {
    pub fn of(hosts: &HostIndex, entries: &[ModEntry], overflow: &[usize]) -> Self {
        let (named, named_lower) = collect_bin_references(entries);
        let slots = || hosts.values().flatten();
        let mut game = GameFiles {
            listed: slots().map(|slot| slot.path_hash).collect(),
            archives: HashMap::new(),
        };
        let mut demand = Self {
            skin0: entries
                .iter()
                .position(|e| skin0::skin0_path_of(e).is_some()),
            borrowable: [Vec::new(), Vec::new()],
            deferred_bins: Vec::new(),
            other_skins: HashSet::new(),
            unreferenced: HashSet::new(),
            is_bin: entries
                .iter()
                .map(|e| e.payload().is_some_and(|p| is_prop(&p)))
                .collect(),
            named,
            named_lower,
            own_slots: slots()
                .filter(|slot| !slot.shared)
                .map(|slot| slot.path_hash)
                .collect(),
        };
        let others = bins_of_other_skins(entries, &demand.named_lower);
        demand.other_skins = (0..entries.len())
            .filter(|&index| others.contains(&entries[index].hash))
            .collect();
        let mut wanted = Vec::new();
        for &index in overflow {
            let Some(entry) = entries.get(index) else {
                continue;
            };
            let is_skin0 = Some(index) == demand.skin0;
            if demand.named.contains(&entry.hash) && !is_skin0 {
                wanted.push(index);
            } else if !game.holds(entry) {
                demand.unreferenced.insert(entry.hash);
            } else if demand.is_bin[index] && !is_skin0 && demand.has_own_slot(entry.hash) {
                demand.deferred_bins.push(index);
            }
        }
        demand.borrowable = demand.by_priority(entries, wanted, &mut game);
        demand
    }

    fn by_priority<'a>(
        &self,
        entries: &'a [ModEntry],
        wanted: Vec<usize>,
        game: &mut GameFiles<'a>,
    ) -> [Vec<usize>; 2] {
        let bins = || entries.iter().zip(&self.is_bin).filter(|(_, bin)| **bin);
        if !bins().any(|(entry, _)| self.unreferenced.contains(&entry.hash)) {
            return [wanted, Vec::new()];
        }
        let mut names: HashMap<u64, Vec<u64>> = HashMap::new();
        let mut starts = Vec::new();
        for (entry, _) in bins() {
            let (named, _) = collect_bin_references(std::iter::once(entry));
            names.entry(entry.hash).or_default().extend(named);
            if game.holds(entry) {
                starts.push(entry.hash);
            }
        }
        let loaded = reachable(&names, &starts);
        let (first, last) = wanted
            .into_iter()
            .partition(|&index| loaded.contains(&entries[index].hash));
        [first, last]
    }

    pub fn has_own_slot(&self, hash: u64) -> bool {
        self.own_slots.contains(&hash)
    }

    pub fn starting_bins(&self, entries: &[ModEntry], loaded: impl Fn(u64) -> bool) -> Vec<u64> {
        entries
            .iter()
            .zip(&self.is_bin)
            .filter(|(entry, is_bin)| {
                **is_bin && (loaded(entry.hash) || self.unreferenced.contains(&entry.hash))
            })
            .map(|(entry, _)| entry.hash)
            .collect()
    }
}
