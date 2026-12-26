use super::*;
use crate::clip_alias::clip_keys;
use crate::clip_looks::{clip_looks, clip_looks_of};
use crate::effects::effect_systems;
use crate::fixed_looks::{fixed_look, fixed_look_of};
use crate::form_marker::mesh_text;
use crate::special_looks::{Model, Shown, SpecialLook, special_look, special_looks_of};

impl StandardChampion {
    pub(super) fn shown_special_look(
        &self,
        source: &[u8],
        generated: &[u8],
        look: &SpecialLook,
    ) -> Result<Shown, ClassicError> {
        self.with_model(source, generated, |model| {
            special_look(generated, look, model)
        })
    }

    fn with_model<T>(
        &self,
        source: &[u8],
        generated: &[u8],
        apply: impl FnOnce(&Model<'_>) -> Result<T, ClassicError>,
    ) -> Result<T, ClassicError> {
        let main = self.alias.to_ascii_lowercase();
        let parts = match mesh_text(source, "simpleSkin")? {
            Some(mesh) => crate::forms::skn_submesh_names(&self.game_file(&mesh)?)?,
            None => Vec::new(),
        };
        let clips = match self.skin_graph(source)? {
            Some((path, graph)) => clip_keys(&self.game_file(&path)?, graph)?,
            None => None,
        };
        let model = Model {
            names: &self.effect_names(source, &effect_systems(generated)?)?,
            bones: &self.bone_names(source)?,
            parts: &parts,
            record: &self.game_file(&character_bin(&main))?,
            clips: &clips.unwrap_or_default(),
        };
        apply(&model)
    }

    pub(super) fn with_fixed_look(
        &self,
        source: &[u8],
        skin: u32,
        generated: Vec<u8>,
    ) -> Result<Vec<u8>, ClassicError> {
        let family = [skin, slot_identity(source)?.parent];
        let Some(look) = fixed_look_of(&self.alias, &family) else {
            return Ok(generated);
        };
        match self.with_model(source, &generated, |model| {
            fixed_look(source, &generated, look, model)
        })? {
            Ok(fixed) => {
                info!(alias = %self.alias, skin, "Parts and effects the game gives this skin by its id are now in the skin itself");
                Ok(fixed)
            }
            Err(reason) => {
                warn!(alias = %self.alias, skin, reason, "The installed game no longer matches this skin's own parts and effects; it goes without them");
                Ok(generated)
            }
        }
    }

    pub(super) fn with_clip_looks(
        &self,
        source: &[u8],
        skin: u32,
        wad_root: &Path,
    ) -> Result<(), ClassicError> {
        let looks = clip_looks_of(&self.alias, &[skin, slot_identity(source)?.parent]);
        if looks.is_empty() {
            return Ok(());
        }
        let Some((path, graph)) = self.skin_graph(source)? else {
            warn!(alias = %self.alias, skin, "The skin names no animation graph; its special clips are not brought back");
            return Ok(());
        };
        let current = self.graph_file(&path, wad_root)?;
        let record = self.game_file(&character_bin(&self.alias.to_ascii_lowercase()))?;
        match clip_looks(&current, graph, &record, &looks)? {
            Ok(changed) => {
                let target = wad_root.join(&path);
                if let Some(dir) = target.parent() {
                    std::fs::create_dir_all(dir)?;
                }
                std::fs::write(&target, changed)?;
                info!(alias = %self.alias, skin, looks = looks.len(), "The special clips the game keeps for this skin now follow their state");
            }
            Err(reason) => {
                warn!(alias = %self.alias, skin, reason, "The installed game no longer matches this skin's special clips; it goes without them");
            }
        }
        Ok(())
    }

    pub(super) fn with_special_look(
        &self,
        source: &[u8],
        skin: u32,
        generated: Vec<u8>,
        cycled: bool,
    ) -> Vec<u8> {
        let parent = slot_identity(source).map_or(0, |identity| identity.parent);
        special_looks_of(&self.alias, &[skin, parent])
            .into_iter()
            .fold(generated, |current, look| {
                let mut look = *look;
                if cycled && look.changes_parts() {
                    info!(alias = %self.alias, skin, parent, "The forms (Ctrl+5) keep this skin's parts; its special look does not change them while they cycle");
                    let Some(effects_alone) = look.without_parts() else {
                        return current;
                    };
                    look = effects_alone;
                }
                match self.shown_special_look(source, &current, &look) {
                    Ok(Ok((next, effects))) => {
                        info!(alias = %self.alias, skin, parent, effects = ?effects, "The special look the game keeps for this skin now follows its state");
                        next
                    }
                    Ok(Err(reason)) => {
                        warn!(alias = %self.alias, skin, parent, reason, "The installed game no longer matches this skin's special look; it goes without it");
                        current
                    }
                    Err(e) => {
                        warn!(alias = %self.alias, skin, parent, error = %e, "Special look not checked; the skin goes without it");
                        current
                    }
                }
            })
    }
}
