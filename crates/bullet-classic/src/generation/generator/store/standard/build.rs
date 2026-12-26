use std::collections::BTreeMap;
use std::time::Instant;

use super::*;
use crate::generation::generator::baseskin::rebase_slot0_identity;
use crate::generation::generator::reuse::ms_since;

impl StandardChampion {
    pub(super) fn build(
        &self,
        skin: u32,
        base_skin: Option<u32>,
        form: Option<u32>,
        mods_dir: &Path,
    ) -> Result<String, ClassicError> {
        let started = Instant::now();
        let main = self.alias.to_ascii_lowercase();
        let target_bin = skin_bin(&main, skin);
        let source =
            self.wad
                .read(wad_path_hash(&target_bin))?
                .ok_or(ClassicError::SkinNotFound {
                    champion_id: 0,
                    skin_id: skin,
                })?;

        let game_parent = match slot_identity(&source) {
            Ok(identity) => {
                (identity.parent != 0 && identity.parent != skin).then_some(identity.parent)
            }
            Err(e) => {
                warn!(alias = %self.alias, skin, error = %e, "Skin identity unreadable; the client's parent skin is used");
                None
            }
        };
        if game_parent.is_some() && base_skin.is_some() && game_parent != base_skin {
            debug!(
                alias = %self.alias,
                skin,
                game_parent = ?game_parent,
                client_base = ?base_skin,
                "The game and the client name different parent skins; the game's is used"
            );
        }
        let base_skin = game_parent.or(base_skin);

        let folder = match form {
            Some(form) => format!("{STANDARD_MOD_PREFIX}{main}_{skin}_form{form}"),
            None => format!("{STANDARD_MOD_PREFIX}{main}_{skin}"),
        };
        let final_dir = mods_dir.join(&folder);
        let key = serde_json::json!({
            "alias": self.alias,
            "skin": skin,
            "base_skin": base_skin,
            "form": form,
            "form_cycle": 5,
            "game_wad": self.wad_stamp,
            "generator": reuse::generator_stamp(),
            "options": format!("{:?}", self.options),
            "baseskin_rebase": 12,
            "state_variants": 10,
        });
        let claim = reuse::Claim::wait_for(&final_dir);
        let Some(rebuild) = reuse::stale_reason(&final_dir, &key) else {
            info!(
                alias = %self.alias,
                skin,
                folder = %folder,
                claim_wait_ms = claim.waited_ms,
                "Generated skin reused; the game archive and Bullet are unchanged"
            );
            return Ok(folder);
        };
        let partial = mods_dir.join(format!("{folder}.partial"));
        remove_if_present(&partial)?;
        let wad_root = partial
            .join("WAD")
            .join(format!("{}.wad.client", self.alias));
        let characters_dir = wad_root.join("data").join("characters");

        let bins_dir = characters_dir.join(&main).join("skins");
        std::fs::create_dir_all(&bins_dir)?;
        let stage = Instant::now();
        let retargeted =
            retarget_skin_bin(&source, &self.alias, skin, 0, self.slot0_identity(&main))?;
        let retargeted = match form {
            Some(form) => self.bake_form(&source, retargeted, form)?,
            None => retargeted,
        };
        let retargeted =
            self.finish_slot0(&main, &self.alias, &source, retargeted, &characters_dir)?;
        let retarget_ms = ms_since(stage);
        let mut shipped = BTreeMap::new();
        let (mut form_cycle_ms, mut missing_clips_ms, mut state_variants_ms, mut aliased_clips) =
            (0, 0, 0, 0);
        let (retargeted, form_cycle) = if form.is_some() {
            (retargeted, "form_variant")
        } else if self.options.graph_in_slot0 {
            (retargeted, "graph_in_slot0")
        } else {
            let stage = Instant::now();
            aliased_clips = self.with_missing_clips(&source, skin, &wad_root)?;
            missing_clips_ms = ms_since(stage);
            let stage = Instant::now();
            let clips = self.with_state_clips(&source, skin, &wad_root);
            if let Err(e) = self.with_clip_looks(&source, skin, &wad_root) {
                warn!(alias = %self.alias, skin, error = %e, "Special clips not checked; the skin goes without them");
            }
            state_variants_ms = ms_since(stage);
            let stage = Instant::now();
            let (cycled, form_cycle) =
                self.with_form_cycle(&source, &target_bin, skin, retargeted, &wad_root)?;
            form_cycle_ms = ms_since(stage);
            let stage = Instant::now();
            let cycled = self.with_state_variants(
                &source,
                skin,
                cycled,
                clips,
                &wad_root,
                form_cycle != "added",
            );
            let cycled = match self.with_fixed_look(&source, skin, cycled.clone()) {
                Ok(fixed) => fixed,
                Err(e) => {
                    warn!(alias = %self.alias, skin, error = %e, "Parts and effects given by the skin id not checked; the skin goes without them");
                    cycled
                }
            };
            let cycled = self.with_special_look(&source, skin, cycled, form_cycle == "added");
            let cycled = self.with_own_graph(&source, skin, cycled, &wad_root)?;
            state_variants_ms += ms_since(stage);
            (cycled, form_cycle)
        };
        let stage = Instant::now();
        let retargeted =
            rebase_slot0_identity(&self.wad, &main, retargeted, &wad_root, &mut shipped)?;
        let rebase_ms = ms_since(stage);
        let mut records = vec![generated_bin_record(
            &self.alias,
            &main,
            skin,
            &source,
            &retargeted,
        )];
        std::fs::write(bins_dir.join("skin0.bin"), retargeted)?;

        let stage = Instant::now();
        let (companions, companions_skipped) =
            self.build_companions(skin, base_skin, &wad_root, &mut shipped, &mut records);
        let companions_ms = ms_since(stage);

        let meta = partial.join("META");
        std::fs::create_dir_all(&meta)?;
        let info = serde_json::json!({
            "Author": "Bullet",
            "Name": format!("{} skin {skin}", self.alias),
            "Version": "1.0",
            "Description": "Generated dynamically from installed game WAD",
        });
        std::fs::write(meta.join("info.json"), info.to_string())?;
        let mut manifest = key;
        manifest["generated"] = serde_json::json!(records);
        std::fs::write(
            meta.join("manifest.json"),
            serde_json::to_vec_pretty(&manifest).map_err(|e| ClassicError::Bin(e.to_string()))?,
        )?;
        remove_if_present(&final_dir)?;
        publish_folder(&partial, &final_dir)?;
        let (files, bytes) = reuse::tree_size(&final_dir);
        info!(
            alias = %self.alias,
            skin,
            form = ?form,
            folder = %folder,
            rebuild = %rebuild,
            companions = ?companions,
            companions_skipped = ?companions_skipped,
            form_cycle,
            aliased_clips,
            files,
            bytes,
            claim_wait_ms = claim.waited_ms,
            retarget_ms,
            form_cycle_ms,
            missing_clips_ms,
            state_variants_ms,
            rebase_ms,
            companions_ms,
            elapsed_ms = ms_since(started),
            "Standard skin mod generated directly from installed game WAD"
        );
        Ok(folder)
    }

    pub(crate) fn build_companions(
        &self,
        skin: u32,
        base_skin: Option<u32>,
        wad_root: &Path,
        shipped: &mut BTreeMap<String, String>,
        records: &mut Vec<serde_json::Value>,
    ) -> (Vec<String>, Vec<String>) {
        let characters_dir = wad_root.join("data").join("characters");
        let mut retargeted_companions = Vec::new();
        let mut skipped = Vec::new();
        for companion in self.companions() {
            let Some(source_skin) = self.companion_source_skin(&companion, skin, base_skin) else {
                skipped.push(format!("{companion} (no skin of its own)"));
                continue;
            };
            let written = self
                .read_skin_bin(&companion, source_skin)
                .and_then(|source| {
                    source.ok_or_else(|| {
                        ClassicError::Bin(format!("{companion} skin{source_skin}.bin vanished"))
                    })
                })
                .and_then(|source| {
                    let retargeted = retarget_skin_bin(
                        &source,
                        &companion,
                        source_skin,
                        0,
                        self.slot0_identity(&companion),
                    )?;
                    let retargeted = self.finish_slot0(
                        &companion,
                        &companion,
                        &source,
                        retargeted,
                        &characters_dir,
                    )?;
                    let retargeted = rebase_slot0_identity(
                        &self.wad, &companion, retargeted, wad_root, shipped,
                    )?;
                    records.push(generated_bin_record(
                        &self.alias,
                        &companion,
                        source_skin,
                        &source,
                        &retargeted,
                    ));
                    Ok(retargeted)
                })
                .and_then(|retargeted| {
                    let comp_dir = characters_dir.join(&companion).join("skins");
                    std::fs::create_dir_all(&comp_dir)?;
                    std::fs::write(comp_dir.join("skin0.bin"), retargeted)?;
                    Ok(())
                });
            if let Err(e) = written {
                warn!(
                    alias = %self.alias,
                    companion = %companion,
                    skin = source_skin,
                    error = %e,
                    "Companion skin not generated; it keeps its base look in this match"
                );
                skipped.push(format!("{companion} (not generated)"));
                continue;
            }
            retargeted_companions.push(companion);
        }
        (retargeted_companions, skipped)
    }
}
