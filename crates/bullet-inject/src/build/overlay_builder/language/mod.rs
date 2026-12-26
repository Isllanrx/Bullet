use super::*;
use crate::wadalign::borrow::prop_file_references;
use crate::wadalign::stats::{self, Failure};
use std::collections::BTreeSet;

const LANGUAGES: [&str; 28] = [
    "ar_ae", "cs_cz", "de_de", "el_gr", "en_au", "en_gb", "en_ph", "en_sg", "en_us", "es_ar",
    "es_es", "es_mx", "fr_fr", "hu_hu", "id_id", "it_it", "ja_jp", "ko_kr", "pl_pl", "pt_br",
    "ro_ro", "ru_ru", "th_th", "tr_tr", "vi_vn", "zh_cn", "zh_my", "zh_tw",
];

const SKIN_SLOTS: u32 = 1000;

const LARGEST_NAMING_BIN: usize = 8 * 1024 * 1024;

struct Move {
    from: u64,
    mount: String,
    to: u64,
    path: String,
}

struct Search<'a> {
    stem: &'a str,
    spoken: Vec<&'a str>,
    installed: Vec<(&'a str, &'a GameWad)>,
    pending: BTreeSet<u64>,
    moves: Vec<Move>,
    moved: usize,
    not_installed: Vec<(u64, String)>,
}

fn is_language(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() == 5
        && bytes[2] == b'_'
        && [0, 1, 3, 4]
            .iter()
            .all(|at| bytes[*at].is_ascii_alphabetic())
}

fn split_language(mount: &str) -> Option<(&str, &str)> {
    mount
        .rsplit_once('.')
        .filter(|(_, language)| is_language(language))
}

fn in_language(path: &str, language: &str) -> Option<String> {
    let segments: Vec<&str> = path.split('/').collect();
    let at = segments.iter().position(|s| is_language(s))?;
    let mut spoken = segments;
    spoken[at] = language;
    Some(spoken.join("/"))
}

fn head_of(entry: &WriterEntry) -> [u8; 4] {
    use std::io::Read;
    let mut head = [0u8; 4];
    if let bullet_wad::writer::Payload::Memory(stored) = &entry.payload {
        let mut stored: &[u8] = stored;
        let read = match CompressionType::from_type_byte(entry.kind) {
            Ok(CompressionType::Raw) => stored.read_exact(&mut head),
            Ok(CompressionType::Zstd) => {
                zstd::Decoder::new(stored).and_then(|mut decoder| decoder.read_exact(&mut head))
            }
            _ => Ok(()),
        };
        if read.is_err() {
            return [0; 4];
        }
    }
    head
}

impl<'a> Search<'a> {
    fn new(game: &'a GameIndexMap, index: &'a ModIndex, mount: &'a str) -> Option<Self> {
        let content = index.mounts.get(mount)?;
        let in_game = game.contains_key(mount);
        let (stem, spoken) = match split_language(mount) {
            Some((stem, language)) if !in_game => (stem, vec![language]),
            _ if in_game => (mount, LANGUAGES.to_vec()),
            _ => return None,
        };
        let installed: Vec<(&str, &GameWad)> = game
            .iter()
            .filter_map(|(name, wad)| {
                split_language(name)
                    .filter(|(of, _)| *of == stem)
                    .map(|(_, language)| (language, wad))
            })
            .collect();
        if installed.is_empty() {
            return None;
        }
        let own = game.get(mount);
        let pending = content
            .entries
            .iter()
            .filter(|(hash, entry)| {
                if own.is_some_and(|wad| wad.contains(**hash)) {
                    return false;
                }
                let head = head_of(entry);
                let movable = if in_game {
                    match content.paths.get(hash) {
                        Some(path) => in_language(path, "").is_some(),
                        None => head == *b"BKHD" || head == *b"r3d2",
                    }
                } else {
                    !head.starts_with(b"RST")
                };
                movable && !game.values().any(|wad| wad.contains(**hash))
            })
            .map(|(hash, _)| *hash)
            .collect();
        Some(Self {
            stem,
            spoken: spoken
                .into_iter()
                .filter(|language| installed.iter().all(|(known, _)| known != language))
                .collect(),
            installed,
            pending,
            moves: Vec::new(),
            moved: 0,
            not_installed: Vec::new(),
        })
    }

    fn settle(&mut self, from: u64, path: &str) {
        let before = self.moves.len();
        for (language, wad) in &self.installed {
            let Some(path) = in_language(path, language) else {
                continue;
            };
            let to = wad_path_hash(&path);
            if wad.contains(to) {
                self.moves.push(Move {
                    from,
                    mount: format!("{}.{language}", self.stem),
                    to,
                    path,
                });
            }
        }
        if self.moves.len() > before {
            self.moved += 1;
        } else {
            self.not_installed.push((from, path.to_owned()));
        }
    }

    fn is_installed_language(&self, path: &str) -> bool {
        self.installed.iter().any(|(language, _)| {
            in_language(path, language).is_some_and(|own| own.eq_ignore_ascii_case(path))
        })
    }

    fn offer_names_in(&mut self, bin: &[u8]) {
        let Some((_, texts)) = stats::parsed(prop_file_references(bin)) else {
            return;
        };
        for text in texts {
            let text = String::from_utf8_lossy(&text);
            for at in 0..self.spoken.len() {
                let Some(path) = in_language(&text, self.spoken[at]) else {
                    break;
                };
                let from = wad_path_hash(&path);
                if self.pending.remove(&from) {
                    self.settle(from, &path);
                }
            }
        }
    }

    fn search_mod(&mut self, index: &ModIndex, mount: &str) {
        if let Some(content) = index.mounts.get(mount) {
            for (hash, path) in &content.paths {
                let spoken = in_language(path, "").is_some() && !self.is_installed_language(path);
                if spoken && self.pending.remove(hash) {
                    self.settle(*hash, path);
                }
            }
        }
        for entry in index.mounts.values().flat_map(|m| m.entries.values()) {
            if self.pending.is_empty() {
                return;
            }
            if let Some(bin) = prop_payload(entry) {
                self.offer_names_in(&bin);
            }
        }
    }

    fn search_game(
        &mut self,
        base: &GameWad,
        every_bin: bool,
        cancel: &AtomicBool,
    ) -> Result<(), InjectError> {
        if self.pending.is_empty() {
            return Ok(());
        }
        let wad = WadFile::open(&base.path).map_err(|e| {
            InjectError::Overlay(format!(
                "could not read the voice names of '{}': {e}",
                base.path.display()
            ))
        })?;
        let stem = self.stem;
        let mut bins: Vec<u64> = (0..SKIN_SLOTS)
            .map(|slot| format!("data/characters/{stem}/skins/skin{slot}.bin"))
            .chain([format!("data/maps/shipping/{stem}/{stem}.bin")])
            .map(|path| wad_path_hash(&path))
            .filter(|hash| wad.contains(*hash))
            .collect();
        if every_bin {
            let first: HashSet<u64> = bins.iter().copied().collect();
            let mut rest: Vec<(usize, u64)> = wad
                .toc()
                .filter(|e| {
                    e.uncompressed_size <= LARGEST_NAMING_BIN && !first.contains(&e.path_hash)
                })
                .map(|e| (e.offset, e.path_hash))
                .collect();
            rest.sort_unstable();
            bins.extend(rest.into_iter().map(|(_, hash)| hash));
        }
        for hash in bins {
            if self.pending.is_empty() {
                break;
            }
            if cancel.load(Ordering::Relaxed) {
                return Err(InjectError::Cancelled);
            }
            let read = wad.read_prefix(hash, 4).and_then(|head| match head {
                Some(head) if is_prop(&head) => wad.read(hash),
                _ => Ok(None),
            });
            match read {
                Ok(Some(bin)) => self.offer_names_in(&bin),
                Ok(None) => {}
                Err(e) => {
                    if stats::failed(Failure::GameRead) {
                        debug!(wad = %base.path.display(), path_hash = format!("{hash:016x}"), error = %e, "Game BIN unreadable while looking for voice names; later failures are only counted");
                    }
                }
            }
        }
        Ok(())
    }
}

pub(super) fn use_installed_language(
    game: &GameIndexMap,
    index: &mut ModIndex,
    cancel: &AtomicBool,
) -> Result<(), InjectError> {
    let mounts: Vec<String> = index.mounts.keys().cloned().collect();
    for mount in &mounts {
        let Some(mut search) = Search::new(game, index, mount) else {
            continue;
        };
        search.search_mod(index, mount);
        if let Some(base) = game.get(search.stem) {
            let every_bin = !game.contains_key(mount) && !search.stem.starts_with("map");
            search.search_game(base, every_bin, cancel)?;
        }
        let Search {
            moves,
            moved,
            not_installed,
            ..
        } = search;
        move_entries(index, mount, moves, moved);
        leave_out_entries(index, mount, &not_installed);
    }
    Ok(())
}

fn move_entries(index: &mut ModIndex, mount: &str, moves: Vec<Move>, moved: usize) {
    let Some(source) = index.mounts.get_mut(mount) else {
        return;
    };
    if moved > 0 {
        info!(
            mod_name = %index.name,
            mount = %mount,
            files = moved,
            "Files made for another language were moved to the installed one"
        );
    }
    let file = source.file.clone();
    let taken: BTreeMap<u64, WriterEntry> = moves
        .iter()
        .filter_map(|step| Some((step.from, source.entries.remove(&step.from)?)))
        .collect();
    for step in moves {
        let Some(entry) = taken.get(&step.from) else {
            continue;
        };
        let target = index.mounts.entry(step.mount).or_insert_with(|| ModMount {
            file: file.clone(),
            entries: BTreeMap::new(),
            paths: BTreeMap::new(),
        });
        target
            .entries
            .entry(step.to)
            .or_insert_with(|| entry.clone());
        target.paths.entry(step.to).or_insert(step.path);
    }
}

fn leave_out_entries(index: &mut ModIndex, mount: &str, not_installed: &[(u64, String)]) {
    let (Some((_, first)), Some(content)) = (not_installed.first(), index.mounts.get_mut(mount))
    else {
        return;
    };
    for (hash, _) in not_installed {
        content.entries.remove(hash);
    }
    index.left_out.push(LeftOut::new(
        &content.file,
        format!(
            "{} files of a language that is not installed and that the installed one does not have, first '{first}'",
            not_installed.len()
        ),
    ));
}

#[cfg(test)]
mod tests;
