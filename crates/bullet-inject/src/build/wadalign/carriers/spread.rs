use super::wanted::is_bin;
use crate::build::wadalign::host_index::{HostIndex, HostSlot};
use crate::build::wadalign::plan::{ModEntry, PlanOutcome};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

const MAX_ARCHIVES_IN_PLACE: usize = 5;

#[derive(Debug, Default)]
pub struct Spread {
    slots: HashMap<(PathBuf, u64), u64>,
}

impl Spread {
    pub fn of(hosts: &HostIndex, entries: &[ModEntry]) -> Self {
        let files: HashMap<u64, &ModEntry> = entries.iter().map(|e| (e.hash, e)).collect();
        let mut held: HashMap<u64, Vec<&HostSlot>> = HashMap::new();
        for slot in hosts.values().flatten() {
            if !slot.shared && files.contains_key(&slot.path_hash) {
                held.entry(slot.path_hash).or_default().push(slot);
            }
        }
        let slots = held
            .into_iter()
            .filter(|(hash, slots)| {
                let archives: HashSet<&Path> = slots.iter().map(|s| s.wad_path.as_path()).collect();
                archives.len() > MAX_ARCHIVES_IN_PLACE && !is_bin(files[hash])
            })
            .flat_map(|(hash, slots)| slots.into_iter().map(move |slot| (slot.key(), hash)))
            .collect();
        Self { slots }
    }

    pub fn take_back(&self, entries: &[ModEntry], plan: &mut PlanOutcome) -> BTreeSet<u64> {
        let mut taken = BTreeSet::new();
        plan.placements.retain(|placed| {
            let key = (placed.wad_path.clone(), placed.data_offset);
            let hash = self.slots.get(&key);
            taken.extend(hash);
            hash.is_none()
        });
        if taken.is_empty() {
            return taken;
        }
        plan.used.retain(|key| !self.slots.contains_key(key));
        plan.placed_entries.retain(|hash| !taken.contains(hash));
        for (index, entry) in entries.iter().enumerate() {
            if taken.contains(&entry.hash) && !plan.overflow.contains(&index) {
                plan.overflow.push(index);
            }
        }
        taken
    }
}
