use std::collections::{BTreeSet, HashSet};
use std::path::Path;

use bullet_wad::hash::relative_path_hash;
use bullet_wad::wad::WadFile;

use super::{GameIndexMap, get_or_index_game};
use crate::error::InjectError;
use crate::mod_compat::{files_under, mod_files, mod_mount};

#[cfg(test)]
mod tests;

#[derive(Default)]
struct Reach {
    mods: Vec<usize>,
    archives: BTreeSet<String>,
    paths: HashSet<u64>,
    anywhere: bool,
}

impl Reach {
    fn of(index: usize, mod_dir: &Path, game: &GameIndexMap) -> Result<Self, InjectError> {
        let unreadable = |path: &Path, e: &dyn std::fmt::Display| {
            InjectError::Overlay(format!("unreadable mod files '{}': {e}", path.display()))
        };
        let mut reach = Self {
            mods: vec![index],
            ..Self::default()
        };
        let found = mod_files(mod_dir);
        if let Some((folder, e)) = found.unreadable.first() {
            return Err(unreadable(folder, e));
        }
        for path in found.wads {
            let mount = mod_mount(&path);
            reach.anywhere |= !game.contains_key(&mount);
            let archive = mount.split('.').next().unwrap_or(&mount).to_owned();
            reach.archives.insert(archive);
            if path.is_file() {
                let wad = WadFile::open(&path).map_err(|e| unreadable(&path, &e))?;
                reach.paths.extend(wad.toc().map(|e| e.path_hash));
                continue;
            }
            let files = files_under(&path).map_err(|e| unreadable(&path, &e))?;
            let hashes = files.iter().map(|(inner, _)| relative_path_hash(inner));
            reach.paths.extend(hashes);
        }
        Ok(reach)
    }

    fn meets(&self, other: &Self) -> bool {
        self.anywhere
            || other.anywhere
            || !self.archives.is_disjoint(&other.archives)
            || !self.paths.is_disjoint(&other.paths)
    }

    fn absorb(&mut self, other: Self) {
        self.mods.extend(other.mods);
        self.archives.extend(other.archives);
        self.paths.extend(other.paths);
        self.anywhere |= other.anywhere;
    }
}

pub fn independent_groups(
    game_dir: &Path,
    mods_dir: &Path,
    mods: &[String],
) -> Result<Vec<Vec<String>>, InjectError> {
    let game = get_or_index_game(game_dir)?;
    let mut groups: Vec<Reach> = Vec::new();
    for (index, name) in mods.iter().enumerate() {
        let mut reach = Reach::of(index, &mods_dir.join(name), &game)?;
        let (touching, apart) = groups.into_iter().partition(|group| group.meets(&reach));
        groups = apart;
        let touching: Vec<Reach> = touching;
        for group in touching {
            reach.absorb(group);
        }
        reach.mods.sort_unstable();
        groups.push(reach);
    }
    groups.sort_by_key(|group| group.mods.first().copied());
    Ok(groups
        .iter()
        .map(|group| {
            let names = group.mods.iter().filter_map(|index| mods.get(*index));
            names.cloned().collect()
        })
        .collect())
}
