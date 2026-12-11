use super::host_index::{HostIndex, HostSlot, SKIPPABLE_TOTAL};
use crate::error::InjectError;
use std::collections::HashSet;
use tracing::{debug, warn};

#[derive(Debug)]
pub struct ModEntry {
    pub path: String,
    pub hash: u64,
    pub data: Vec<u8>,
}

#[derive(Debug)]
pub struct Placement {
    pub entry: ModEntry,
    pub wad_name: String,
    pub slot: HostSlot,
    pub compressed: Vec<u8>,
}

pub fn compress(data: &[u8]) -> Result<Vec<u8>, InjectError> {
    zstd::bulk::compress(data, 3)
        .map_err(|e| InjectError::Overlay(format!("wadalign compress: {e}")))
}

pub fn compute(hosts: &HostIndex, entries: Vec<ModEntry>) -> Result<Vec<Placement>, InjectError> {
    let mut used: HashSet<(String, u64)> = HashSet::new();
    let mut placements = Vec::with_capacity(entries.len());

    for entry in entries {
        let compressed = compress(&entry.data)?;
        let needed = compressed.len();

        let found = hosts
            .iter()
            .flat_map(|(name, slots)| slots.iter().map(move |s| (name, s)))
            .find(|(name, slot)| {
                !used.contains(&((*name).clone(), slot.path_hash)) && slot.capacity >= needed
            });

        match found {
            Some((wad_name, slot)) => {
                used.insert((wad_name.clone(), slot.path_hash));
                debug!(
                    path = %entry.path,
                    wad = %wad_name,
                    slot_hash = format!("{:016x}", slot.path_hash),
                    stored_bytes = compressed.len(),
                    "Mod entry placed in host slot"
                );
                placements.push(Placement {
                    entry,
                    wad_name: wad_name.clone(),
                    slot: slot.clone(),
                    compressed,
                });
            }
            None => {
                warn!(
                    path = %entry.path,
                    needed_bytes = needed + SKIPPABLE_TOTAL,
                    "No host slot large enough; entry skipped this session"
                );
            }
        }
    }

    Ok(placements)
}
