use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Merge {
    Overlay,
    EntriesOnly,
}

pub(super) fn add_overlay_mod(
    game: &BTreeMap<String, GameWad>,
    index: &ModIndex,
    overlay: &mut BTreeMap<String, OverlayWad>,
    mounts: &mut MountRoles,
    merge: Merge,
    cancel: &AtomicBool,
) -> Result<bool, InjectError> {
    let mut merged = false;
    for (mount, content) in &index.mounts {
        let base_name = match game.get(mount) {
            Some(_) => mount.clone(),
            None => match find_by_overlap(game, &content.entries) {
                Some(found) => found,
                None => {
                    debug!(
                        mod_name = %index.name,
                        mount = %mount,
                        "Nothing left in this mount replaces a game entry; it is not merged"
                    );
                    continue;
                }
            },
        };

        let (entries, identical) =
            drop_entries_identical_to_game(game, &base_name, &content.entries);
        let dropped = identical.len();
        mounts.identical += dropped;
        if dropped > 0 {
            debug!(
                mod_name = %index.name,
                mount = %mount,
                dropped,
                "Mod entries identical to the game were dropped (no-ops, #165)"
            );
        }

        if entries.is_empty() {
            debug!(
                mod_name = %index.name,
                mount = %mount,
                "Nothing of this mount is merged (identical to the game)"
            );
            continue;
        }

        merged = true;
        let base = clone_into(overlay, game, &base_name, merge)?;
        for (hash, entry) in &entries {
            base.writer.insert(*hash, entry.clone());
            if let Some(p) = content.paths.get(hash) {
                base.paths.entry(*hash).or_insert_with(|| p.clone());
            }
        }
        if merge == Merge::EntriesOnly {
            for (hash, checksum) in &identical {
                if let Some(entry) = content.entries.get(hash)
                    && prop_payload(entry).is_some()
                {
                    let as_in_game = WriterEntry {
                        checksum: *checksum,
                        ..entry.clone()
                    };
                    base.writer.insert(*hash, as_in_game);
                }
            }
        }
        mounts.bases.insert(base_name.clone());

        let base_is_tft = is_tft_mount(&base_name);
        for (other_name, other) in game {
            if cancel.load(Ordering::Relaxed) {
                return Err(InjectError::Cancelled);
            }
            if *other_name == base_name || (!base_is_tft && is_tft_mount(other_name)) {
                continue;
            }
            let shared: Vec<(&u64, &WriterEntry)> = entries
                .iter()
                .filter(|(hash, _)| other.contains(**hash))
                .collect();
            if shared.is_empty() {
                continue;
            }
            tracing::trace!(
                mod_name = %index.name,
                mount = %other_name,
                shared = shared.len(),
                "Game WAD shares entries with the mod; it takes them too"
            );
            let copy = clone_into(overlay, game, other_name, merge)?;
            for (hash, entry) in shared {
                copy.writer.insert(*hash, entry.clone());
                if let Some(p) = content.paths.get(hash) {
                    copy.paths.entry(*hash).or_insert_with(|| p.clone());
                }
            }
            mounts.shared.insert(other_name.clone());
        }
    }
    Ok(merged)
}

fn clone_into<'a>(
    overlay: &'a mut BTreeMap<String, OverlayWad>,
    game: &BTreeMap<String, GameWad>,
    name: &str,
    merge: Merge,
) -> Result<&'a mut OverlayWad, InjectError> {
    if !overlay.contains_key(name) {
        let source = game
            .get(name)
            .ok_or_else(|| InjectError::Overlay(format!("game mount '{name}' vanished")))?;
        let writer = match merge {
            Merge::Overlay => rebased_writer(source)?,
            Merge::EntriesOnly => {
                let mut writer = WadWriter::default();
                writer.add_source(&source.path);
                writer
            }
        };
        overlay.insert(
            name.to_owned(),
            OverlayWad {
                relpath: source.relpath.clone(),
                writer,
                paths: BTreeMap::new(),
            },
        );
    }
    overlay
        .get_mut(name)
        .ok_or_else(|| InjectError::Overlay(format!("overlay mount '{name}' vanished")))
}

fn rebased_writer(source: &GameWad) -> Result<WadWriter, InjectError> {
    let wad = WadFile::open_toc_only(&source.path).map_err(|e| {
        InjectError::Overlay(format!(
            "could not read game WAD '{}': {e}",
            source.path.display()
        ))
    })?;
    let mut writer = WadWriter::rebased_on(&wad);
    let index = writer.add_source(&source.path);
    for entry in wad.toc() {
        writer.insert(entry.path_hash, WriterEntry::from_wad(index, entry));
    }
    Ok(writer)
}

#[cfg(test)]
mod tests;
