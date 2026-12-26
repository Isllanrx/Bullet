use std::collections::{BTreeMap, BTreeSet};

use super::*;
use crate::bone_effects::{bone_effects, state_bone};
use crate::camera_effects::camera_effects;
use crate::clip_family::clip_family;
use crate::effect_keys::effect_keys;
use crate::effects::{system_names, unplayed_effects};
use crate::form_marker::mesh_text;
use crate::gear_toggle::bin_error;
use crate::paired_effects::{paired_effect, sided_effect};
use crate::part_family::{part_family, shown_parts};
use crate::variants::{SpellState, spell_states};

pub(super) struct StateClips {
    record: Vec<u8>,
    states: Vec<SpellState>,
    followed: Option<SpellState>,
}

impl StandardChampion {
    pub(super) fn game_file(&self, path: &str) -> Result<Vec<u8>, ClassicError> {
        self.wad
            .read(wad_path_hash(&path.to_ascii_lowercase()))?
            .ok_or_else(|| ClassicError::Bin(format!("{path} is not in the game")))
    }

    pub(super) fn graph_file(&self, path: &str, wad_root: &Path) -> Result<Vec<u8>, ClassicError> {
        match std::fs::read(wad_root.join(path)) {
            Ok(bytes) => Ok(bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => self.game_file(path),
            Err(e) => Err(e.into()),
        }
    }

    fn state_clips(
        &self,
        skin: u32,
        source: &[u8],
        states: &[SpellState],
        wad_root: &Path,
    ) -> Result<Option<SpellState>, ClassicError> {
        let main = self.alias.to_ascii_lowercase();
        let base_key = prop_key_hash(&format!("Characters/{}/Animations/Skin0", self.alias));
        let Some((path, graph)) = self.skin_graph(source)?.filter(|(_, key)| *key != base_key)
        else {
            debug!(alias = %self.alias, skin, "No animation graph of its own; no clip variants to look for");
            return Ok(None);
        };
        let current = self.graph_file(&path, wad_root)?;
        let base = self.game_file(&animation_bin(&main, 0))?;
        match clip_family(&current, graph, &base, base_key, states)? {
            Ok(family) => {
                let target = wad_root.join(&path);
                if let Some(dir) = target.parent() {
                    std::fs::create_dir_all(dir)?;
                }
                std::fs::write(&target, &family.graph)?;
                info!(
                    alias = %self.alias,
                    skin,
                    suffix = %family.suffix,
                    buff = %family.state.script,
                    clips = ?family
                        .clips
                        .iter()
                        .map(|(clip, variant)| format!("{clip:08x}->{variant:08x}"))
                        .collect::<Vec<_>>(),
                    "Clip variants the game picks by skin id now follow the spell's buff"
                );
                Ok(Some(family.state))
            }
            Err(reason @ ("variant_state_unknown" | "variants_only_of_spells")) => {
                warn!(alias = %self.alias, skin, reason, "Clip variants found but no spell state explains them; the skin keeps its default clips");
                Ok(None)
            }
            Err(reason) => {
                debug!(alias = %self.alias, skin, reason, "No clip variants to bring back");
                Ok(None)
            }
        }
    }

    fn state_parts(
        &self,
        skin: u32,
        source: &[u8],
        generated: Vec<u8>,
        states: &[SpellState],
    ) -> Result<Vec<u8>, ClassicError> {
        let (Some(mesh), Some(hidden)) = (
            mesh_text(source, "simpleSkin")?,
            mesh_text(source, "initialSubmeshToHide")?,
        ) else {
            debug!(alias = %self.alias, skin, "No parts hidden at the start; no second look to bring back");
            return Ok(generated);
        };
        let parts = crate::forms::skn_submesh_names(&self.game_file(&mesh)?)?;
        let mut shown: BTreeSet<u32> = shown_parts(source)?;
        if let Some((graph, _)) = self.skin_graph(source)? {
            shown.extend(shown_parts(&self.game_file(&graph)?)?);
        }
        match part_family(&generated, &parts, &hidden, &shown, states)? {
            Ok(family) => {
                info!(alias = %self.alias, skin, buff = %family.buff, show = ?family.show, hide = ?family.hide, "The skin's second look now follows the ultimate's buff");
                Ok(family.skin)
            }
            Err(reason @ "second_look_state_unknown") => {
                warn!(alias = %self.alias, skin, reason, "The skin has a second look but the ultimate has no buff of its own; the look is not shown");
                Ok(generated)
            }
            Err(reason) => {
                debug!(alias = %self.alias, skin, reason, "No second look to bring back");
                Ok(generated)
            }
        }
    }

    pub(crate) fn bone_names(&self, bin: &[u8]) -> Result<Vec<String>, ClassicError> {
        let path = mesh_text(bin, "skeleton")?
            .ok_or_else(|| ClassicError::Bin("the skin names no skeleton".into()))?;
        Ok(crate::skeleton::parse(&self.game_file(&path)?)?
            .joints
            .into_iter()
            .map(|joint| joint.name)
            .collect())
    }

    fn state_effects(
        &self,
        skin: u32,
        source: &[u8],
        generated: Vec<u8>,
        state: &SpellState,
    ) -> Result<Vec<u8>, ClassicError> {
        let default = self.game_file(&skin_bin(&self.alias.to_ascii_lowercase(), 0))?;
        let Some(bone) = state_bone(
            &self.bone_names(source)?,
            &self.bone_names(&default)?,
            &state.script,
        ) else {
            debug!(alias = %self.alias, skin, spell = %state.script, "No bone of its own for the spell; its effects stay where the game puts them");
            return Ok(generated);
        };
        match bone_effects(&generated, source, &default, &bone, state)? {
            Ok(effects) => {
                info!(alias = %self.alias, skin, bone = %effects.bone, buff = %state.script, empowered = ?state.empowered, effects = ?effects.effects, "The spell's effects now play on the skin's own bone");
                Ok(effects.skin)
            }
            Err(reason) => {
                warn!(alias = %self.alias, skin, bone = %bone, reason, "The spell's effects could not be moved to the skin's own bone");
                Ok(generated)
            }
        }
    }

    pub(super) fn effect_names(
        &self,
        source: &[u8],
        wanted: &BTreeSet<u32>,
    ) -> Result<BTreeMap<u32, String>, ClassicError> {
        let mut wanted = wanted.clone();
        let source = parse_prop_file(source).map_err(bin_error)?;
        let mut found = system_names(&source, &wanted)?;
        for link in &source.links {
            wanted.retain(|system| !found.contains_key(system));
            if wanted.is_empty() {
                break;
            }
            if link.to_ascii_lowercase().contains("/animations/") {
                continue;
            }
            if let Some(bytes) = self.wad.read(wad_path_hash(&link.to_ascii_lowercase()))? {
                let linked = parse_prop_file(&bytes).map_err(bin_error)?;
                found.extend(system_names(&linked, &wanted)?);
            }
        }
        Ok(found)
    }

    fn played_graphs(
        &self,
        source: &[u8],
        generated: &[u8],
        wad_root: &Path,
    ) -> Result<Vec<Vec<u8>>, ClassicError> {
        let Some((path, _)) = self.skin_graph(source)? else {
            return Ok(Vec::new());
        };
        let mut graphs = vec![self.game_file(&path)?];
        let links = parse_prop_file(generated).map_err(bin_error)?.links;
        for link in links
            .iter()
            .map(|link| link.to_ascii_lowercase())
            .filter(|link| link.contains("/animations/"))
        {
            match std::fs::read(wad_root.join(link)) {
                Ok(bytes) => graphs.push(bytes),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e.into()),
            }
        }
        Ok(graphs)
    }

    fn unused_effects(
        &self,
        source: &[u8],
        generated: &[u8],
        wad_root: &Path,
    ) -> Result<BTreeMap<String, u32>, ClassicError> {
        let default = self.game_file(&skin_bin(&self.alias.to_ascii_lowercase(), 0))?;
        let graphs = self.played_graphs(source, generated, wad_root)?;
        let own = unplayed_effects(generated, &default, &graphs)?;
        if own.is_empty() {
            return Ok(BTreeMap::new());
        }
        let found = self.effect_names(source, &own.values().copied().collect())?;
        Ok(own
            .into_iter()
            .filter_map(|(key, system)| found.get(&system).map(|name| (name.clone(), key)))
            .collect())
    }

    fn state_keys(
        &self,
        skin: u32,
        source: &[u8],
        generated: Vec<u8>,
        record: &[u8],
    ) -> Result<Vec<u8>, ClassicError> {
        let default = self.game_file(&skin_bin(&self.alias.to_ascii_lowercase(), 0))?;
        match effect_keys(&generated, source, &default, record, &|bin, wanted| {
            self.effect_names(bin, wanted)
        })? {
            Ok(repair) => {
                info!(alias = %self.alias, skin, effects = ?repair.effects, "Effects the game picks by skin id now answer to the default skin's names");
                Ok(repair.skin)
            }
            Err(reason) => {
                debug!(alias = %self.alias, skin, reason, "Every effect name of the default skin already leads to the skin's effect");
                Ok(generated)
            }
        }
    }

    fn state_unused(
        &self,
        skin: u32,
        source: &[u8],
        generated: Vec<u8>,
        states: &[SpellState],
        wad_root: &Path,
    ) -> Result<Vec<u8>, ClassicError> {
        let unused = self.unused_effects(source, &generated, wad_root)?;
        let shown = self.state_camera(skin, &unused, generated, states)?;
        if !unused.keys().any(|name| sided_effect(name).is_some()) {
            return Ok(shown);
        }
        match self.state_pair(skin, source, &unused, &shown, states) {
            Ok(paired) => Ok(paired.unwrap_or(shown)),
            Err(e) => {
                warn!(alias = %self.alias, skin, error = %e, "Effects of a pair of bones not checked; the skin goes without them");
                Ok(shown)
            }
        }
    }

    fn state_pair(
        &self,
        skin: u32,
        source: &[u8],
        unused: &BTreeMap<String, u32>,
        generated: &[u8],
        states: &[SpellState],
    ) -> Result<Option<Vec<u8>>, ClassicError> {
        let default = self.game_file(&skin_bin(&self.alias.to_ascii_lowercase(), 0))?;
        let own = self.bone_names(source)?;
        match paired_effect(generated, unused, &own, &self.bone_names(&default)?, states)? {
            Ok(shown) => {
                info!(alias = %self.alias, skin, effect = %shown.effect, buff = %shown.buff, bones = ?shown.bones, "An effect the game picks by skin id now plays on the skin's own pair of bones while the spell's buff lasts");
                Ok(Some(shown.skin))
            }
            Err(reason @ "no_paired_effect") => {
                debug!(alias = %self.alias, skin, reason, "No effect of a pair of bones to bring back");
                Ok(None)
            }
            Err(reason) => {
                warn!(alias = %self.alias, skin, reason, "Effects of a pair of bones found but not brought back");
                Ok(None)
            }
        }
    }

    fn state_camera(
        &self,
        skin: u32,
        unused: &BTreeMap<String, u32>,
        generated: Vec<u8>,
        states: &[SpellState],
    ) -> Result<Vec<u8>, ClassicError> {
        match camera_effects(&generated, unused, states)? {
            Ok(shown) => {
                info!(alias = %self.alias, skin, effects = ?shown.effects, "Screen effects the game picks by skin id now play while their spell lasts");
                Ok(shown.skin)
            }
            Err(reason @ "no_camera_effect") => {
                debug!(alias = %self.alias, skin, reason, unused = unused.len(), "No screen effect to bring back");
                Ok(generated)
            }
            Err(reason) => {
                warn!(alias = %self.alias, skin, reason, "Screen effects found but not brought back");
                Ok(generated)
            }
        }
    }

    pub(super) fn with_state_clips(
        &self,
        source: &[u8],
        skin: u32,
        wad_root: &Path,
    ) -> Option<StateClips> {
        let main = self.alias.to_ascii_lowercase();
        let (record, states) = match self.game_file(&character_bin(&main)).and_then(|record| {
            let states = spell_states(&record, &self.alias)?;
            Ok((record, states))
        }) {
            Ok(found) => found,
            Err(e) => {
                warn!(alias = %self.alias, skin, error = %e, "Spell states unreadable; looks tied to spells are not brought back");
                return None;
            }
        };
        let followed = self
            .state_clips(skin, source, &states, wad_root)
            .unwrap_or_else(|e| {
                warn!(alias = %self.alias, skin, error = %e, "Clip variants not checked; the skin keeps its default clips");
                None
            });
        Some(StateClips {
            record,
            states,
            followed,
        })
    }

    pub(super) fn with_state_variants(
        &self,
        source: &[u8],
        skin: u32,
        generated: Vec<u8>,
        clips: Option<StateClips>,
        wad_root: &Path,
        second_look: bool,
    ) -> Vec<u8> {
        let Some(StateClips {
            record,
            states,
            followed,
        }) = clips
        else {
            return generated;
        };
        let mut skin_bin = match self.state_keys(skin, source, generated.clone(), &record) {
            Ok(next) => next,
            Err(e) => {
                warn!(alias = %self.alias, skin, error = %e, "Effect names not checked; the skin keeps the ones it came with");
                generated
            }
        };
        if second_look {
            skin_bin = match self.state_parts(skin, source, skin_bin.clone(), &states) {
                Ok(next) => next,
                Err(e) => {
                    warn!(alias = %self.alias, skin, error = %e, "Second look not checked; the skin keeps its default parts");
                    skin_bin
                }
            };
        }
        skin_bin = match self.state_unused(skin, source, skin_bin.clone(), &states, wad_root) {
            Ok(next) => next,
            Err(e) => {
                warn!(alias = %self.alias, skin, error = %e, "Effects the game picks by skin id not checked; the skin goes without them");
                skin_bin
            }
        };
        let Some(state) = followed else {
            return skin_bin;
        };
        match self.state_effects(skin, source, skin_bin.clone(), &state) {
            Ok(next) => next,
            Err(e) => {
                warn!(alias = %self.alias, skin, error = %e, "Spell effects not checked; they stay where the game puts them");
                skin_bin
            }
        }
    }
}
