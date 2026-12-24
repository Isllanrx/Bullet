use super::*;
use crate::effects::effect_systems;
use crate::form_marker::mesh_text;
use crate::special_looks::{Model, SpecialLook, special_look, special_looks_of};

impl StandardChampion {
    pub(super) fn shown_special_look(
        &self,
        source: &[u8],
        generated: &[u8],
        look: &SpecialLook,
    ) -> Result<Result<(Vec<u8>, Vec<String>), &'static str>, ClassicError> {
        let main = self.alias.to_ascii_lowercase();
        let parts = match mesh_text(source, "simpleSkin")? {
            Some(mesh) => crate::forms::skn_submesh_names(&self.game_file(&mesh)?)?,
            None => Vec::new(),
        };
        let model = Model {
            names: &self.effect_names(source, &effect_systems(generated)?)?,
            bones: &self.bone_names(source)?,
            parts: &parts,
            record: &self.game_file(&character_bin(&main))?,
        };
        special_look(generated, look, &model)
    }

    pub(super) fn with_special_look(
        &self,
        source: &[u8],
        skin: u32,
        generated: Vec<u8>,
    ) -> Vec<u8> {
        let parent = slot_identity(source).map_or(0, |identity| identity.parent);
        special_looks_of(&self.alias, &[skin, parent])
            .into_iter()
            .fold(generated, |current, look| {
                match self.shown_special_look(source, &current, look) {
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
