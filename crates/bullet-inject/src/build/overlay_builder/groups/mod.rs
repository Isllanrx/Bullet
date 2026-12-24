use std::collections::{BTreeSet, HashSet};
use std::path::Path;

use bullet_wad::hash::{mount_name, relative_path_hash};
use bullet_wad::wad::WadFile;

use super::{GameIndexMap, collect_files, collect_mod_wads, get_or_index_game};
use crate::error::InjectError;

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
            anywhere: mod_dir.join("RAW").is_dir(),
            ..Self::default()
        };
        let wad_dir = mod_dir.join("WAD");
        let mut wads = Vec::new();
        collect_mod_wads(&wad_dir, &mut wads, &mut Vec::new())
            .map_err(|e| unreadable(&wad_dir, &e))?;
        for path in wads {
            let mount = mount_name(&path.file_name().unwrap_or_default().to_string_lossy());
            reach.anywhere |= !game.contains_key(&mount);
            let archive = mount.split('.').next().unwrap_or(&mount).to_owned();
            reach.archives.insert(archive);
            if path.is_file() {
                let wad = WadFile::open(&path).map_err(|e| unreadable(&path, &e))?;
                reach.paths.extend(wad.toc().map(|e| e.path_hash));
                continue;
            }
            let mut files = Vec::new();
            collect_files(&path, &mut files).map_err(|e| unreadable(&path, &e))?;
            reach.paths.extend(files.iter().map(|file| {
                let relative = file.strip_prefix(&path).unwrap_or(file);
                relative_path_hash(&relative.to_string_lossy().replace('\\', "/"))
            }));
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
