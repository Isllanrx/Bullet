pub(crate) use super::compat::drop_incompatible_mods;
#[cfg(test)]
pub(crate) use super::extract::extracted_mod_is_complete;
pub(crate) use super::extract::prepare_mod_directory;
use super::*;

const NAME_NEEDS: Duration = Duration::from_secs(5);

pub(crate) fn time_for_the_name(
    game_expected_by: Option<std::time::Instant>,
    now: std::time::Instant,
) -> bool {
    game_expected_by.is_none_or(|by| by.saturating_duration_since(now) >= NAME_NEEDS)
}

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

    pub(super) fn parent_skin(&self, champ_id: u32) -> Option<u32> {
        let state = self.state_rx.borrow();
        [&state.overlay_target, &state.hovered_skin]
            .into_iter()
            .flatten()
            .find(|target| target.champion_id == champ_id)
            .map(|target| target.skin_id)
    }

    pub(crate) async fn loading_name_mod(
        &self,
        picks: Vec<bullet_classic::loading_name::LoadingNamePick>,
        other_mods: Vec<PathBuf>,
    ) -> Option<String> {
        let game_expected_by = self.state_rx.borrow().game_starts_by();
        if super::Prep::current() == super::Prep::Arm
            && !time_for_the_name(game_expected_by, std::time::Instant::now())
        {
            info!("The game is about to start; the skin goes in without its loading-screen name");
            return None;
        }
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

    pub(crate) async fn classic_name_mod(
        &self,
        key: ArmKey,
        entry_id: u32,
        client_alias: Option<String>,
    ) -> Option<String> {
        use bullet_classic::generator::{resolve_alias_with_id, slots_for};

        let regular = bullet_classic::builder::normalize_champion_id(key.champ_id);
        let game_dir = self.effective_game_dir(None);
        let mods_dir = self.paths.mods_dir.clone();
        let library_dir = self.paths.library_dir.join(regular.to_string());
        let resolved = tokio::task::spawn_blocking({
            let game_dir = game_dir.clone();
            move || {
                resolve_alias_with_id(
                    &game_dir,
                    client_alias.as_deref(),
                    Some(regular),
                    &library_dir,
                )
            }
        })
        .await;
        let alias = resolved.unwrap_or_else(|e| {
            warn!(error = %e, "Champion alias task failed; the card keeps the game's name");
            None
        })?;
        let pick = bullet_classic::loading_name::LoadingNamePick {
            mod_folder: mods_dir.join(format!("classic_name_{alias}")),
            alias: Some(alias),
            skin_id: entry_id,
            parent_skin_id: self.parent_skin(key.champ_id),
            classic_slots: slots_for(key.classic_slot),
        };
        let folder = self.loading_name_mod(vec![pick], Vec::new()).await?;
        if super::Prep::current() == super::Prep::Arm {
            drop(tokio::task::spawn_blocking(move || {
                bullet_inject::provider::on_disk::prepare_name(&game_dir, &mods_dir);
            }));
        }
        Some(folder)
    }

    pub(crate) async fn stage_custom_mods(
        &self,
        selection: bullet_core::mods::ModSelection,
        champions: Vec<u32>,
    ) -> Vec<String> {
        let roots = self.paths.mod_roots.clone();
        let mods_dir = self.paths.mods_dir.clone();
        let game_dir = self.effective_game_dir(None);
        let staging = super::Prep::current().staging();
        let stop = super::stop_flag();
        let staged = tokio::task::spawn_blocking(move || {
            let mut staged: Vec<String> = Vec::new();
            for champion in champions {
                let champion = Some(champion);
                let catalog = bullet_core::mods::scan_catalog(&roots, champion, &|_| true);
                for name in bullet_app::mods_store::stage_selected_keep_existing(
                    &catalog, &selection, champion, &mods_dir, &staged, staging, &stop,
                ) {
                    if !staged.contains(&name) {
                        staged.push(name);
                    }
                }
            }
            if stop.load(std::sync::atomic::Ordering::SeqCst) {
                return Vec::new();
            }
            bullet_app::mods_store::prune_stale_staged(&mods_dir, &staged);

            let staged =
                bullet_inject::gamedata::materialize_gamedata_mods(staged, &mods_dir, &game_dir);
            drop_incompatible_mods(staged, &mods_dir, &game_dir)
        })
        .await;
        staged.unwrap_or_else(|e| {
            warn!(error = %e, "Custom mod staging task failed; continuing without them");
            Vec::new()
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
                        let parent_skin_id = self.parent_skin(champ_id);
                        loading_picks.push(bullet_classic::loading_name::LoadingNamePick {
                            mod_folder: self.paths.mods_dir.join(first),
                            alias: None,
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
            let staged = self.stage_custom_mods(selection, champions).await;
            for name in &staged {
                other_mod_paths.push(self.paths.mods_dir.join(name));
            }
            mods.extend(staged);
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
                            alias: None,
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
