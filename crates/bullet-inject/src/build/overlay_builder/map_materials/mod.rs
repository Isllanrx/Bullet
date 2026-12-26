mod complete;
mod names;

#[cfg(test)]
mod install_tests;
#[cfg(test)]
mod tests;

use std::collections::{BTreeSet, HashMap};

use bullet_wad::align::SlotSpec;
use bullet_wad::error::WadError;
use bullet_wad::hash::{content_checksum, prop_key_hash};
use bullet_wad::prop::{PropFile, parse_prop_file, serialize_prop_file};
use bullet_wad::writer::Payload;

use super::*;
use complete::{Names, drop_unnamed, fits, has_room, missing_from, take_from};
use names::{is_geometry, map_names};

struct MapFiles {
    name: String,
    geometry: u64,
    materials: u64,
}

struct MapWad {
    wad: WadFile,
    donors: Vec<u64>,
    named: HashMap<u64, Names>,
}

fn checkpoint(cancel: &AtomicBool) -> Result<(), WadError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(WadError::Cancelled);
    }
    Ok(())
}

enum Completion {
    NotNeeded,
    Completed {
        file: PropFile,
        added: usize,
        dropped: usize,
    },
    Refused(String),
}

pub(super) fn complete_map_materials(
    game: &GameIndexMap,
    queue: &mut [ModIndex],
    cancel: &AtomicBool,
) -> Result<(), InjectError> {
    for (mount, game_wad) in game {
        let list = wad_path_hash(&format!("data/maps/shipping/{mount}/{mount}.bin"));
        if !game_wad.contains(list) {
            continue;
        }
        let replaced = replaced_geometries(game_wad, queue);
        if replaced.is_empty() {
            continue;
        }
        let failed = |e: WadError| match e {
            WadError::Cancelled => InjectError::Cancelled,
            other => InjectError::Overlay(format!(
                "could not read the map materials of '{}': {other}",
                game_wad.path.display()
            )),
        };
        checkpoint(cancel).map_err(failed)?;
        let (mut wad, maps) = MapWad::open(&game_wad.path, list).map_err(failed)?;
        let mut slots: BTreeMap<Option<usize>, Vec<&MapFiles>> = BTreeMap::new();
        for map in maps.iter().filter(|map| replaced.contains(&map.geometry)) {
            let offset = wad.wad.entry(map.geometry).map(|entry| entry.offset);
            slots.entry(offset).or_default().push(map);
        }
        for maps in slots.values() {
            complete_slot(&mut wad, maps, queue, cancel).map_err(failed)?;
        }
    }
    Ok(())
}

fn replaced_geometries(game_wad: &GameWad, queue: &[ModIndex]) -> BTreeSet<u64> {
    queue
        .iter()
        .flat_map(|index| index.mounts.values())
        .flat_map(|mount| &mount.entries)
        .filter(|(hash, entry)| game_wad.contains(**hash) && is_geometry(entry))
        .map(|(hash, _)| *hash)
        .collect()
}

fn winner(queue: &[ModIndex], hash: u64) -> Option<(&str, &WriterEntry)> {
    queue.iter().rev().find_map(|index| {
        index
            .mounts
            .values()
            .find_map(|mount| mount.entries.get(&hash))
            .map(|entry| (index.name.as_str(), entry))
    })
}

fn complete_slot(
    wad: &mut MapWad,
    maps: &[&MapFiles],
    queue: &mut [ModIndex],
    cancel: &AtomicBool,
) -> Result<(), WadError> {
    let mut completed = Vec::new();
    for map in maps {
        checkpoint(cancel)?;
        let Some((mod_name, geometry)) = winner(queue, map.geometry) else {
            continue;
        };
        let completion = match wad.completion(map, geometry, queue, cancel) {
            Err(WadError::InvalidProp(reason)) => Completion::Refused(reason),
            other => other?,
        };
        match completion {
            Completion::NotNeeded => {}
            Completion::Completed {
                file,
                added,
                dropped,
            } => {
                let entry = optimal_raw(serialize_prop_file(&file)?)?;
                completed.push((*map, mod_name.to_owned(), entry, added, dropped));
            }
            Completion::Refused(reason) => {
                warn!(
                    mod_name = %mod_name,
                    map = %map.name,
                    reason = %reason,
                    "The mod's map geometry was left out; the match keeps the game's own map"
                );
                leave_out(maps, queue);
                return Ok(());
            }
        }
    }
    for (map, mod_name, entry, added, dropped) in completed {
        for mount in queue
            .iter_mut()
            .flat_map(|index| index.mounts.values_mut())
            .filter(|mount| {
                mount.entries.contains_key(&map.geometry)
                    || mount.entries.contains_key(&map.materials)
            })
        {
            mount.entries.insert(map.materials, entry.clone());
        }
        info!(
            mod_name = %mod_name,
            map = %map.name,
            added,
            dropped,
            "The map materials the mod's geometry needs were added from the game's own files"
        );
    }
    Ok(())
}

fn leave_out(maps: &[&MapFiles], queue: &mut [ModIndex]) {
    for mount in queue.iter_mut().flat_map(|index| index.mounts.values_mut()) {
        for map in maps {
            if mount.entries.remove(&map.geometry).is_some() {
                mount.entries.remove(&map.materials);
            }
        }
    }
}

impl MapWad {
    fn open(path: &Path, list: u64) -> Result<(Self, Vec<MapFiles>), WadError> {
        let wad = WadFile::open(path)?;
        let maps: Vec<MapFiles> = map_names::<2>(&wad.read(list)?.unwrap_or_default())
            .into_iter()
            .map(|name| MapFiles {
                geometry: wad_path_hash(&format!("data/{name}.mapgeo")),
                materials: wad_path_hash(&format!("data/{name}.materials.bin")),
                name,
            })
            .filter(|map| wad.contains(map.geometry) && wad.contains(map.materials))
            .collect();
        let mut donors: Vec<u64> = maps.iter().map(|map| map.materials).collect();
        donors.sort_by_key(|hash| (wad.entry(*hash).map(|entry| entry.offset), *hash));
        donors.dedup();
        let named = HashMap::new();
        Ok((Self { wad, donors, named }, maps))
    }

    fn completion(
        &mut self,
        map: &MapFiles,
        geometry: &WriterEntry,
        queue: &[ModIndex],
        cancel: &AtomicBool,
    ) -> Result<Completion, WadError> {
        let Payload::Memory(stored) = &geometry.payload else {
            return Ok(Completion::NotNeeded);
        };
        let Some(wanted) = self.names_of(content_checksum(stored), |_| {
            Ok(decoded_mod_entry(geometry))
        })?
        else {
            return Ok(Completion::NotNeeded);
        };
        let own = winner(queue, map.materials).map(|(_, entry)| entry);
        let mut file = match own {
            None => self.materials(map.materials)?,
            Some(entry) => match decoded_mod_entry(entry) {
                Some(bytes) => parse_prop_file(&bytes)?,
                None => {
                    return Ok(Completion::Refused(
                        "the mod's own materials file cannot be decoded".into(),
                    ));
                }
            },
        };
        let mut missing = missing_from(&file, &wanted);
        if missing.is_empty() {
            return Ok(Completion::NotNeeded);
        }
        let before = file.entries.len();
        for donor in &self.donors {
            if missing.is_empty() {
                break;
            }
            checkpoint(cancel)?;
            take_from(self.materials(*donor)?, &mut file, &mut missing)?;
        }
        if !missing.is_empty() {
            let first: Vec<&str> = missing
                .iter()
                .take(3)
                .filter_map(|key| wanted.get(key).map(String::as_str))
                .collect();
            return Ok(Completion::Refused(format!(
                "{} of its materials exist neither in the mod nor in the game's map files: {}",
                missing.len(),
                first.join(", ")
            )));
        }
        let added = file.entries.len() - before;
        let Some(slot) = self.slot(map.materials) else {
            return Ok(Completion::NotNeeded);
        };
        checkpoint(cancel)?;
        if has_room(&file, &slot)? {
            return Ok(Completion::Completed {
                file,
                added,
                dropped: 0,
            });
        }
        let game_named = self.game_names(map.geometry)?;
        match drop_unnamed(&file, &wanted, &game_named, &slot, cancel)? {
            Some(smaller) if !smaller.game_needs || self.geometry_is_placed(map, queue) => {
                Ok(Completion::Completed {
                    file: smaller.file,
                    added,
                    dropped: smaller.dropped,
                })
            }
            _ if own.is_some() => Ok(Completion::Completed {
                file,
                added,
                dropped: 0,
            }),
            Some(_) => Ok(Completion::Refused(format!(
                "the {added} materials it needs replace some of the game's own map, and the geometry does not fit the game's file"
            ))),
            None => Ok(Completion::Refused(format!(
                "the {added} materials it needs do not fit the game's materials file"
            ))),
        }
    }

    fn slot(&self, hash: u64) -> Option<SlotSpec> {
        self.wad.entry(hash).map(|entry| SlotSpec {
            csz: entry.compressed_size,
            usz: entry.uncompressed_size,
            checksum: entry.checksum,
            kind: entry.compression,
        })
    }

    fn geometry_is_placed(&self, map: &MapFiles, queue: &[ModIndex]) -> bool {
        let content = |hash: u64| {
            winner(queue, hash).and_then(|(_, entry)| match &entry.payload {
                Payload::Memory(stored) => Some(content_checksum(stored)),
                _ => None,
            })
        };
        let (Some(slot), Some(checksum)) = (self.slot(map.geometry), content(map.geometry)) else {
            return false;
        };
        let offset = self.wad.entry(map.geometry).map(|entry| entry.offset);
        let alike = self
            .wad
            .toc()
            .filter(|entry| Some(entry.offset) == offset)
            .all(|entry| content(entry.path_hash) == Some(checksum));
        alike
            && winner(queue, map.geometry)
                .and_then(|(_, entry)| decoded_mod_entry(entry))
                .is_some_and(|bytes| fits(&bytes, &slot))
    }

    fn materials(&self, hash: u64) -> Result<PropFile, WadError> {
        parse_prop_file(&self.wad.read(hash)?.unwrap_or_default())
    }

    fn game_names(&mut self, geometry: u64) -> Result<Names, WadError> {
        let checksum = self.wad.entry(geometry).map_or(0, |entry| entry.checksum);
        let names = self.names_of(checksum, |wad| wad.read(geometry))?;
        Ok(names.unwrap_or_default())
    }

    fn names_of(
        &mut self,
        checksum: u64,
        read: impl FnOnce(&WadFile) -> Result<Option<Vec<u8>>, WadError>,
    ) -> Result<Option<Names>, WadError> {
        if let Some(names) = self.named.get(&checksum) {
            return Ok(Some(names.clone()));
        }
        let Some(bytes) = read(&self.wad)? else {
            return Ok(None);
        };
        let names: Names = map_names::<4>(&bytes)
            .into_iter()
            .map(|name| (prop_key_hash(&name), name))
            .collect();
        self.named.insert(checksum, names.clone());
        Ok(Some(names))
    }
}
