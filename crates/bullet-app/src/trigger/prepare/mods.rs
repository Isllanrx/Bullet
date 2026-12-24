#[cfg(test)]
pub(crate) use super::extract::extracted_mod_is_complete;
pub(crate) use super::extract::prepare_mod_directory;
use super::*;

impl InjectionTrigger {
    async fn tft_mod(&self) -> Option<String> {
        let loadout = self.state_rx.borrow().tft_loadout.clone();
        let game_dir = self.effective_game_dir(None);
        let mods_dir = self.paths.mods_dir.clone();
        let built = tokio::task::spawn_blocking(move || {
            bullet_classic::tft::build_tft_mod(&game_dir, &mods_dir, &loadout)
        })
        .await;
        match built {
            Ok(Ok(folder)) => folder,
            Ok(Err(e)) => {
                warn!(error = %e, "TFT cosmetic mod build failed");
                None
            }
            Err(e) => {
                warn!(error = %e, "TFT cosmetic build task failed");
                None
            }
        }
    }

    pub(crate) async fn loading_name_mod(
        &self,
        picks: Vec<bullet_classic::loading_name::LoadingNamePick>,
        other_mods: Vec<PathBuf>,
    ) -> Option<String> {
        let game_dir = self.effective_game_dir(None);
        let mods_dir = self.paths.mods_dir.clone();
        let built = tokio::task::spawn_blocking(move || {
            bullet_classic::loading_name::build_loading_name_mod(
                &game_dir,
                &mods_dir,
                &picks,
                &other_mods,
            )
        })
        .await;
        built.unwrap_or_else(|e| {
            warn!(error = %e, "Loading-screen name task failed; the card keeps the game's name");
            None
        })
    }

    pub(crate) async fn collect_mods(
        &self,
        key: ArmKey,
        report_failure: bool,
    ) -> Option<Vec<String>> {
        let started = std::time::Instant::now();
        if is_classic(key.champ_id) {
            let mut mods = self.classic_mods(key).await.unwrap_or_default();
            if key.tft != 0 {
                mods.extend(self.tft_mod().await);
            }

            if key.party != 0 {
                mods.extend(self.party_mods(key).await.0);
            }
            return (!mods.is_empty()).then_some(mods);
        }

        let mut mods = Vec::new();
        let mut loading_picks = Vec::new();
        let custom_skin_champs: std::collections::HashSet<u32> =
            self.state_rx.borrow().mods.skin.keys().copied().collect();
        for (champ_id, entry_id) in key.picks() {
            if custom_skin_champs.contains(&champ_id) {
                continue;
            }
            match self
                .prepare_package(champ_id, entry_id, report_failure)
                .await
            {
                Some(prepared) => {
                    if let Some(first) = prepared.first() {
                        let parent_skin_id = {
                            let state = self.state_rx.borrow();
                            state
                                .overlay_target
                                .as_ref()
                                .filter(|t| t.champion_id == champ_id)
                                .map(|t| t.skin_id)
                        };
                        loading_picks.push(bullet_classic::loading_name::LoadingNamePick {
                            mod_folder: self.paths.mods_dir.join(first),
                            skin_id: entry_id,
                            parent_skin_id,
                            classic_slots: Vec::new(),
                        });
                    }
                    mods.extend(prepared);
                }
                None if !key.lobby => return None,
                None => prep_event!(
                    WARN,
                    champ_id,
                    entry_id,
                    "The skin for this lobby champion could not be prepared; it will look stock"
                ),
            }
        }

        let mut other_mod_paths: Vec<PathBuf> = Vec::new();
        if key.mods != 0 {
            let (selection, champions) = {
                let state = self.state_rx.borrow();
                let champions: Vec<u32> = match state.lobby.as_ref().filter(|_| key.lobby) {
                    Some(lobby) => lobby.champions(),
                    None => vec![key.champ_id],
                };
                (state.mods.clone(), champions)
            };
            let current = if key.lobby {
                lobby_mods_fingerprint(&selection, &champions)
            } else {
                selection.fingerprint(Some(key.champ_id))
            };
            if current != key.mods {
                debug!(
                    champ_id = key.champ_id,
                    "Mod selection changed since the build was scheduled"
                );
            }
            let roots = self.paths.mod_roots.clone();
            let mods_dir = self.paths.mods_dir.clone();
            let game_dir = self.effective_game_dir(None);
            let staging = super::Prep::current().staging();
            let staged = tokio::task::spawn_blocking(move || {
                let mut staged: Vec<String> = Vec::new();
                for champion in champions {
                    let champion = Some(champion);
                    let catalog = bullet_core::mods::scan_catalog(&roots, champion, &|_| true);
                    for name in bullet_app::mods_store::stage_selected_keep_existing(
                        &catalog, &selection, champion, &mods_dir, &staged, staging,
                    ) {
                        if !staged.contains(&name) {
                            staged.push(name);
                        }
                    }
                }
                bullet_app::mods_store::prune_stale_staged(&mods_dir, &staged);

                let staged = bullet_inject::gamedata::materialize_gamedata_mods(
                    staged, &mods_dir, &game_dir,
                );
                drop_incompatible_mods(staged, &mods_dir, &game_dir)
            })
            .await;
            match staged {
                Ok(staged) => {
                    for name in &staged {
                        other_mod_paths.push(self.paths.mods_dir.join(name));
                    }
                    mods.extend(staged);
                }
                Err(e) => {
                    warn!(error = %e, "Custom mod staging task failed; continuing without them")
                }
            }
        }

        if key.tft != 0 {
            mods.extend(self.tft_mod().await);
        }

        if key.party != 0 {
            let (party, party_picks) = self.party_mods(key).await;
            loading_picks.extend(party_picks);
            mods.extend(party);
        }

        if !loading_picks.is_empty() {
            mods.extend(self.loading_name_mod(loading_picks, other_mod_paths).await);
        }

        if mods.is_empty() {
            prep_event!(
                WARN,
                champ_id = key.champ_id,
                elapsed_ms = started.elapsed().as_millis(),
                "Nothing could be prepared for this build; no overlay will be made"
            );
            return None;
        }
        prep_event!(
            INFO,
            champ_id = key.champ_id,
            mods = ?mods,
            elapsed_ms = started.elapsed().as_millis(),
            "Mods prepared for the overlay build, in merge order"
        );
        Some(mods)
    }

    pub(crate) async fn party_mods(
        &self,
        key: ArmKey,
    ) -> (
        Vec<String>,
        Vec<bullet_classic::loading_name::LoadingNamePick>,
    ) {
        let (accepted, rejected) = party_skins(&self.state_rx.borrow());
        if let Some((_, reason)) = rejected.first() {
            prep_event!(
                WARN,
                rejected = rejected.len(),
                first_reason = ?reason,
                "Party skins not injected"
            );
        }
        if bullet_core::party::party_fingerprint(&accepted) != key.party {
            debug!("Party skins changed since the build was scheduled; using the current ones");
        }

        let mut staged = Vec::new();
        let mut picks = Vec::new();
        let mut failed: Vec<(u32, u32)> = Vec::new();
        let total = accepted.len();
        for (champion_id, entry_id) in accepted {
            let prepared = if is_classic(champion_id) {
                self.prepare_classic_party_skin(champion_id, entry_id).await
            } else {
                self.prepare_package(champion_id, entry_id, false).await
            };
            match prepared {
                Some(names) => {
                    if let Some(first) = names.first() {
                        let classic_slots = if is_classic(champion_id) {
                            bullet_classic::generator::slots_for(None)
                        } else {
                            Vec::new()
                        };
                        picks.push(bullet_classic::loading_name::LoadingNamePick {
                            mod_folder: self.paths.mods_dir.join(first),
                            skin_id: entry_id,
                            parent_skin_id: None,
                            classic_slots,
                        });
                    }
                    staged.extend(names);
                }
                None => failed.push((champion_id, entry_id)),
            }
        }
        if !failed.is_empty() {
            prep_event!(
                WARN,
                prepared = total - failed.len(),
                failed = ?failed,
                "Some teammates' skins could not be prepared; they will look stock to you"
            );
        } else if total > 0 {
            prep_event!(INFO, prepared = total, "Party skins prepared");
        }
        (staged, picks)
    }

    pub(crate) fn hash_table_path(&self) -> PathBuf {
        self.paths.tools_dir.join("hashes.game.txt")
    }
}

pub(crate) fn generation_options() -> bullet_classic::generator::GenerationOptions {
    let set = |n: &str, v: &str| std::env::var(n).is_ok_and(|x| x.trim().eq_ignore_ascii_case(v));
    let options = bullet_classic::generator::GenerationOptions {
        graph_in_slot0: set(bullet_core::env::SKIN_GRAPH, "slot0"),
        chroma_keeps_classification: set(bullet_core::env::CHROMA_CLASSIFICATION, "source"),
    };
    if options != bullet_classic::generator::GenerationOptions::default() {
        info!(?options, "Skin generation test variant active");
    }
    options
}

pub(crate) fn drop_incompatible_mods(
    staged: Vec<String>,
    mods_dir: &Path,
    game_dir: &Path,
) -> Vec<String> {
    let game = match bullet_inject::overlay_builder::get_or_index_game(game_dir) {
        Ok(game) => game,
        Err(e) => {
            warn!(
                error = %e,
                mods = staged.len(),
                "Custom mods not checked against the installed patch: the game could not be indexed"
            );
            return staged;
        }
    };
    let game_hashes = bullet_inject::mod_compat::game_hash_set(&game);
    let mut repairer = bullet_inject::mod_compat::Repairer::new(&game, &game_hashes);
    let mut kept = Vec::with_capacity(staged.len());
    for name in staged {
        let wads = bullet_inject::mod_compat::mod_wads(&mods_dir.join(&name));
        let own = bullet_inject::mod_compat::mod_hashes(&wads);
        let mut dangling = Vec::new();
        let mut unreadable = Vec::new();
        let mut unchecked = 0usize;
        let mut first_unchecked: Option<String> = None;
        for wad in &wads {
            let found = match bullet_inject::mod_compat::check(wad, &game_hashes, &own) {
                Ok(compat) if compat.is_compatible() => continue,
                Ok(compat) => compat.dangling,
                Err(e) => {
                    unchecked += 1;
                    first_unchecked.get_or_insert_with(|| e.to_string());
                    continue;
                }
            };
            match repairer.repair(wad, &own) {
                Ok(repair) if !repair.relinks.is_empty() => info!(
                    mod_name = %name,
                    wad = %wad.display(),
                    relinks = repair.relinks.len(),
                    "Custom mod relinked to the files of the installed patch"
                ),
                Ok(_) => {}
                Err(e) => warn!(
                    mod_name = %name,
                    error = %e,
                    "Custom mod could not be relinked to the installed patch"
                ),
            }
            match bullet_inject::mod_compat::check(wad, &game_hashes, &own) {
                Ok(compat) => {
                    dangling.extend(compat.dangling);
                    unreadable.extend(compat.unreadable);
                }
                Err(e) => {
                    unchecked += 1;
                    first_unchecked.get_or_insert_with(|| e.to_string());
                    dangling.extend(found);
                }
            }
        }
        if let Some(first_error) = first_unchecked {
            warn!(
                mod_name = %name,
                unchecked,
                wads = wads.len(),
                first_error,
                "Custom mod WADs could not be checked against the installed patch; it is kept as it is"
            );
        }
        if let Some(first) = unreadable.first() {
            warn!(
                mod_name = %name,
                entries = unreadable.len(),
                first,
                "Custom mod has PROP entries that could not be read; it is kept as it is"
            );
        }
        if dangling.is_empty() {
            kept.push(name);
        } else {
            warn!(
                mod_name = %name,
                dangling = ?dangling,
                "Custom mod is incompatible with the installed patch (its PROP links a .bin the \
                 game no longer has); dropped so it does not crash the game on the loading screen"
            );
        }
    }
    kept
}

pub(crate) fn find_skin_archive(
    candidate_roots: &[PathBuf],
    champ_id: u32,
    skin_id: u32,
) -> Option<PathBuf> {
    let champ = champ_id.to_string();
    let skin = skin_id.to_string();
    let file = format!("{skin_id}.fantome");
    let joined = format!("{champ_id}_{skin_id}.fantome");
    for root in candidate_roots.iter().filter(|r| r.is_dir()) {
        let candidates = [
            root.join(&champ).join(&skin).join(&file),
            root.join(&champ).join(&file),
            root.join(&joined),
            root.join(&file),
        ];
        if let Some(found) = candidates.into_iter().find(|p| p.is_file()) {
            return Some(found);
        }
        let dir = root.join(&champ).join(&skin);
        if dir.is_dir() {
            return Some(dir);
        }
    }
    None
}
