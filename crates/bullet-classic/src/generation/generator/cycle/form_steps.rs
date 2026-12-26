use super::form_models::MergedModels;
use super::*;

pub(crate) struct Animations(pub(crate) Vec<(String, Vec<u8>)>);

pub(crate) struct Markers {
    pub(crate) names: Vec<String>,
    pub(crate) keys: Vec<u32>,
}

impl StandardChampion {
    pub(crate) fn animations(
        &self,
        links: &[String],
        wad_root: &Path,
    ) -> Result<Animations, ClassicError> {
        let mut out = Vec::new();
        for link in links {
            let path = link.to_ascii_lowercase();
            if !path.contains("/animations/") {
                continue;
            }
            let bytes = match std::fs::read(wad_root.join(&path)) {
                Ok(repaired) => Some(repaired),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    self.wad.read(wad_path_hash(&path))?
                }
                Err(e) => return Err(e.into()),
            };
            if let Some(bytes) = bytes {
                out.push((path, bytes));
            }
        }
        Ok(Animations(out))
    }

    pub(crate) fn cycle_mesh(
        &self,
        merged: Option<&MergedModels>,
        generated: &[u8],
    ) -> Result<Option<(String, Vec<u8>)>, ClassicError> {
        if let Some(m) = merged {
            return Ok(Some((m.mesh_path.to_ascii_lowercase(), m.mesh.clone())));
        }
        let Some(path) = crate::form_marker::mesh_text(generated, "simpleSkin")? else {
            debug!(alias = %self.alias, "Form cycle skipped: the skin names no mesh");
            return Ok(None);
        };
        let path = path.to_ascii_lowercase();
        let Some(skn) = self.wad.read(wad_path_hash(&path))? else {
            debug!(alias = %self.alias, mesh = %path, "Form cycle skipped: the mesh is not in the game");
            return Ok(None);
        };
        Ok(Some((path, skn)))
    }

    pub(crate) fn mesh_with_room(
        &self,
        skn: Vec<u8>,
        source: &[u8],
        links: &[String],
        markers: usize,
        copies: &[(String, String)],
        hidden: &BTreeSet<u32>,
    ) -> Result<(Vec<u8>, Vec<String>), ClassicError> {
        let kept = |skn| Ok((skn, Vec::new()));
        let wanted = crate::form_marker::parts_over_limit(&skn, markers + copies.len());
        if wanted == 0 {
            return kept(skn);
        }
        let mut uses = crate::part_join::PartUses::default();
        uses.add(source)?;
        for link in links {
            let Some(bytes) = self.wad.read(wad_path_hash(&link.to_ascii_lowercase()))? else {
                debug!(alias = %self.alias, file = %link, "Mesh parts not joined: a linked file is not in the archive of the champion");
                return kept(skn);
            };
            uses.add(&bytes)?;
        }
        let rules = crate::part_join::PartRules {
            copies: |part: &str| {
                copies
                    .iter()
                    .filter(|(s, _)| s.eq_ignore_ascii_case(part))
                    .count()
            },
            together: |a: &str, b: &str| uses.always_together(prop_key_hash(a), prop_key_hash(b)),
            unseen: |part: &str| {
                let part = prop_key_hash(part);
                hidden.contains(&part) && uses.never_drawn(part)
            },
        };
        let Some(joined) = crate::part_join::join_parts(&skn, wanted, &rules)? else {
            debug!(alias = %self.alias, wanted, "Mesh parts not joined: too few of them always appear together or are never drawn");
            return kept(skn);
        };
        info!(alias = %self.alias, parts = ?joined.parts, "Mesh parts that always appear together, or that nothing ever draws, gave their room to the forms");
        Ok((joined.mesh, joined.parts))
    }

    pub(crate) fn cycle_markers(
        &self,
        merged: Option<&MergedModels>,
        forms: usize,
        animations: &Animations,
    ) -> Result<Option<Markers>, ClassicError> {
        let Some(m) = merged else {
            let names = crate::form_marker::marker_names(forms);
            let markers = names.iter().map(|name| prop_key_hash(name)).collect();
            return Ok(Some(Markers {
                names,
                keys: markers,
            }));
        };
        let mut hidden = BTreeSet::new();
        for (_, bytes) in &animations.0 {
            hidden.extend(crate::form_mesh::hidden_by_clips(bytes)?);
        }
        match crate::form_mesh::marker_parts(&m.parts, |p: &str| m.part_size(p), &hidden) {
            Ok(keys) => Ok(Some(Markers {
                names: Vec::new(),
                keys,
            })),
            Err(e) => {
                warn!(alias = %self.alias, reason = %e, "Form cycle skipped: no part can mark a form");
                Ok(None)
            }
        }
    }

    pub(crate) fn cycle_graph(
        &self,
        source: &[u8],
        graph: u32,
        merged: Option<&MergedModels>,
        swaps: &[crate::gear_toggle::GearSwap],
        markers: &[u32],
        animations: &Animations,
    ) -> Result<Option<(String, Vec<u8>)>, ClassicError> {
        let situations = match merged {
            Some(_) => crate::form_transition::situation_keys(source)?,
            None => BTreeSet::new(),
        };
        let mut bones = None;
        for (path, bytes) in &animations.0 {
            let transitioned;
            let swaps = match merged {
                Some(m) => {
                    let transitions = crate::form_transition::transition_clips(
                        bytes,
                        graph,
                        &situations,
                        &m.tokens,
                    )?;
                    let mut with = swaps.to_vec();
                    for (swap, transition) in with.iter_mut().zip(transitions) {
                        swap.transition = transition;
                    }
                    transitioned = with;
                    transitioned.as_slice()
                }
                None => swaps,
            };
            let build =
                |joints| crate::form_graph::build_form_graph(bytes, graph, swaps, markers, joints);
            let built = match (build(merged.map(|m| m.joints))?, merged) {
                (None, None) => {
                    let joints = *bones.get_or_insert_with(|| {
                        self.bone_names(source)
                            .inspect_err(|e| warn!(alias = %self.alias, error = %e, "Skeleton unreadable; only graphs with their own bone masks can take the form cycle"))
                            .ok()
                            .map(|names| names.len())
                    });
                    match joints {
                        Some(_) => build(joints)?,
                        None => None,
                    }
                }
                (built, _) => built,
            };
            if let Some((graph_bin, _)) = built {
                let transitions = swaps.iter().filter(|s| s.transition.is_some()).count();
                debug!(alias = %self.alias, graph = %path, transitions, "Form graph built");
                return Ok(Some((path.clone(), graph_bin)));
            }
        }
        warn!(alias = %self.alias, graphs = animations.0.len(), "Form cycle skipped: no linked animation graph could take the cycle");
        Ok(None)
    }
}
