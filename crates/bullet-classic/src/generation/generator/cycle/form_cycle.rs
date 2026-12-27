use super::form_models::ModelPlan;
use super::*;
use crate::gear_toggle::bin_error;

fn swaps_of(gear_bodies: &[Vec<u8>]) -> Result<Vec<crate::gear_toggle::GearSwap>, ClassicError> {
    gear_bodies
        .iter()
        .map(|body| crate::gear_toggle::gear_swap(body))
        .collect()
}

impl StandardChampion {
    pub fn form_coverage(
        &self,
        skin: u32,
    ) -> Result<Option<(usize, crate::form_gear::GearCoverage)>, ClassicError> {
        let Some(source) = self.wad.read(wad_path_hash(&skin_bin(
            &self.alias.to_ascii_lowercase(),
            skin,
        )))?
        else {
            return Ok(None);
        };
        let Some(super::form_models::FormGears {
            bodies: gear_bodies,
            plan,
        }) = self.form_gears(&source)?
        else {
            return Ok(None);
        };
        let (gear_bodies, model) = match plan {
            ModelPlan::Merged(m) => {
                let outcome = m.outcome();
                (m.gear_bodies, Some(outcome))
            }
            ModelPlan::Shared => (gear_bodies, None),
            ModelPlan::Refused(reason) => (
                gear_bodies,
                Some(crate::form_gear::ModelOutcome::Refused(reason)),
            ),
        };
        let swaps = swaps_of(&gear_bodies)?;
        let mut coverage = crate::form_gear::gear_coverage(&source, &gear_bodies, &swaps)?;
        coverage.model = model;
        Ok(Some((swaps.len(), coverage)))
    }

    fn form_cycle(
        &self,
        source: &[u8],
        source_path: &str,
        skin_num: u32,
        generated: &[u8],
        wad_root: &Path,
    ) -> Result<Result<FormCycle, &'static str>, ClassicError> {
        let Some(super::form_models::FormGears {
            bodies: gear_bodies,
            plan,
        }) = self.form_gears(source)?
        else {
            return Ok(Err("no_forms"));
        };
        let (gear_bodies, merged, generated) = match plan {
            ModelPlan::Merged(mut m) => {
                let generated =
                    crate::form_mesh::point_at(generated, &m.mesh_path, &m.skeleton_path)?;
                (std::mem::take(&mut m.gear_bodies), Some(m), generated)
            }
            ModelPlan::Shared => (gear_bodies, None, generated.to_vec()),
            ModelPlan::Refused(reason) => {
                warn!(
                    alias = %self.alias,
                    reason = %reason,
                    "A form of this skin uses another mesh or skeleton that cannot share one model with the others; the skin keeps its first form"
                );
                return Ok(Err("model_refused"));
            }
        };
        let generated = generated.as_slice();
        let swaps = swaps_of(&gear_bodies)?;
        let initially_hidden: BTreeSet<u32> =
            crate::form_marker::mesh_text(generated, "initialSubmeshToHide")?
                .unwrap_or_default()
                .split(|c: char| c.is_whitespace() || matches!(c, ',' | '|' | ':'))
                .filter(|name| !name.is_empty())
                .map(prop_key_hash)
                .collect();
        let swaps = crate::form_state::keep_default_visible(&swaps, &initially_hidden);
        let mut coverage = crate::form_gear::gear_coverage(source, &gear_bodies, &swaps)?;
        coverage.model = merged.as_ref().map(|m| m.outcome());
        if coverage.mesh_swap {
            warn!(
                alias = %self.alias,
                "A form of this skin uses another mesh or skeleton; Ctrl+5 cannot show it, so the skin keeps its first form"
            );
            return Ok(Err("mesh_swap"));
        }
        let Some((mesh_path, skn)) = self.cycle_mesh(merged.as_ref(), generated)? else {
            return Ok(Err("no_mesh"));
        };
        let mesh_parts: BTreeSet<String> = crate::forms::skn_submesh_names(&skn)?
            .into_iter()
            .map(|name| name.to_ascii_lowercase())
            .collect();
        let parsed = parse_prop_file(source).map_err(bin_error)?;
        let animations = self.animations(&parsed.links, wad_root)?;
        let Some(super::form_steps::Markers {
            names,
            keys: markers,
        }) = self.cycle_markers(merged.as_ref(), swaps.len(), &animations)?
        else {
            return Ok(Err("no_marker_part"));
        };
        let mut materials =
            crate::form_gear::material_plan(&gear_bodies, &swaps, &initially_hidden)?;
        materials
            .copies
            .retain(|copy| mesh_parts.contains(&copy.source.to_ascii_lowercase()));
        let pairs = |copies: &[crate::form_gear::PartCopy]| -> Vec<(String, String)> {
            copies
                .iter()
                .map(|c| (c.source.clone(), c.name.clone()))
                .collect()
        };
        let (skn, gone) = match &merged {
            Some(_) => (skn, Vec::new()),
            None => self.mesh_with_room(
                skn,
                source,
                &parsed.links,
                names.len(),
                &pairs(&materials.copies),
                &initially_hidden,
            )?,
        };
        materials
            .copies
            .retain(|c| !gone.iter().any(|part| part.eq_ignore_ascii_case(&c.source)));
        let swaps = crate::form_gear::with_copies(&swaps, &materials.copies);
        let copies = pairs(&materials.copies);
        let mesh = if names.is_empty() && copies.is_empty() {
            Some(skn)
        } else {
            crate::form_marker::add_parts(&skn, &names, &copies)
        };
        let Some(mesh) = mesh else {
            warn!(
                alias = %self.alias,
                mesh = %mesh_path,
                copies = ?copies,
                "Form cycle skipped: the mesh cannot take the markers and per-form part copies"
            );
            return Ok(Err("mesh_rejects_markers"));
        };
        let Some(skin) = parsed
            .entries
            .iter()
            .find(|e| e.class_hash == SKIN_DATA_CLASS)
        else {
            return Ok(Err("no_skin_object"));
        };
        let graph = field_value(
            &skin.body,
            &[
                prop_key_hash("skinAnimationProperties"),
                prop_key_hash("animationGraphData"),
            ],
        )
        .map_err(bin_error)?
        .and_then(|v| v.as_u32());
        let Some(graph) = graph else {
            return Ok(Err("no_animation_graph"));
        };
        if graph == prop_key_hash(&format!("Characters/{}/Animations/Skin0", self.alias)) {
            return Ok(Err("default_skin_graph"));
        }
        let Some(mut graph_file) = self.cycle_graph(
            source,
            graph,
            merged.as_ref(),
            &swaps,
            &markers,
            &animations,
        )?
        else {
            return Ok(Err("graph_rejects_cycle"));
        };
        let form_drivers = crate::form_state::form_drivers(&markers);
        let mut drivers = 0;
        let skin0 = match crate::gear_toggle::drive_by_parts(generated, &form_drivers)? {
            Some((bytes, count)) => {
                drivers += count;
                bytes
            }
            None => generated.to_vec(),
        };
        let hidden: Vec<String> = names
            .iter()
            .chain(copies.iter().map(|(_, name)| name))
            .chain(merged.iter().flat_map(|m| m.extra_parts()))
            .cloned()
            .collect();
        let skin0 = match crate::form_marker::hide_at_start(&skin0, &hidden)? {
            Some(bytes) => bytes,
            None => {
                warn!(alias = %self.alias, parts = hidden.len(), "Form parts not hidden at start; the skin bin cannot take the list");
                skin0
            }
        };
        let skin0 = match crate::form_state::persist_forms(&skin0, &swaps, &markers)? {
            Some(bytes) => bytes,
            None => {
                warn!(alias = %self.alias, forms = swaps.len(), "Form state not persisted; the skin bin has no skin object for it");
                skin0
            }
        };
        let skin0 = match crate::form_gear::apply_gears(&skin0, &gear_bodies, &markers, &materials)?
        {
            Some(bytes) => bytes,
            None => {
                debug!(alias = %self.alias, "No gear field of the skin bin needed a per-form change");
                skin0
            }
        };
        let mut effect_bins = vec![source.to_vec()];
        for link in parsed
            .links
            .iter()
            .filter(|l| !l.to_ascii_lowercase().contains("/animations/"))
        {
            effect_bins.extend(self.wad.read(wad_path_hash(&link.to_ascii_lowercase()))?);
        }
        let bone = match (&merged, crate::form_marker::mesh_text(&skin0, "skeleton")?) {
            (Some(m), _) => crate::vfx_markers::ground_bone(&m.skeleton),
            (None, Some(path)) => self
                .wad
                .read(wad_path_hash(&path.to_ascii_lowercase()))?
                .and_then(|skl| crate::vfx_markers::ground_bone(&skl)),
            (None, None) => None,
        };
        let (skin0, effects, form_keys) = match &bone {
            Some(bone) => {
                let gated = crate::form_vfx::gate_form_effects(
                    &skin0,
                    &crate::form_vfx::FormEffects {
                        bins: &effect_bins,
                        gear_bodies: &gear_bodies,
                        markers: &markers,
                        bone,
                    },
                )?;
                match gated {
                    Some(gated) => gated,
                    None => {
                        debug!(alias = %self.alias, "No form effect needed gating");
                        (skin0, 0, crate::form_vfx::FormKeys::new())
                    }
                }
            }
            None => {
                warn!(alias = %self.alias, "No ground bone in the skeleton; effects are not gated per form and show in every form");
                (skin0, 0, crate::form_vfx::FormKeys::new())
            }
        };
        match crate::clip_effects::fire_own_effects(&graph_file.1, graph, &form_keys) {
            Ok(Some((bytes, events))) => {
                debug!(alias = %self.alias, events, "Clip events fire each form's own effect system");
                graph_file.1 = bytes;
            }
            Ok(None) => {}
            Err(e) => {
                warn!(alias = %self.alias, error = %e, "Per-form clip effect rewrite failed; keeping shared effect keys");
            }
        }
        crate::form_trace::trace(&crate::form_trace::FormTrace {
            wad: &self.wad,
            alias: &self.alias,
            skin_bin: source,
            graph_path: &graph_file.0,
            graph_key: graph,
            generated_graph: &graph_file.1,
            swaps: &swaps,
            markers: &std::iter::once(0)
                .chain(markers.iter().copied())
                .collect::<Vec<_>>(),
        });
        let mut files = Vec::new();
        let mut sound_events = 0;
        let skin0 = match self.form_audio(source, &graph_file.1, graph, swaps.len(), &skin0) {
            Some(audio) => {
                sound_events = audio.events;
                graph_file.1 = audio.graph;
                files.push((audio.bank_path.to_ascii_lowercase(), audio.bank));
                audio.skin0
            }
            None => skin0,
        };
        let unique_graph = prop_key_hash(&format!(
            "Characters/{}/Animations/BulletFormsSkin{skin_num}",
            self.alias
        ));
        let unique_graph_link = format!(
            "DATA/Characters/{}/Animations/Skin{skin_num}_BulletForms.bin",
            self.alias
        );
        let moves = std::collections::BTreeMap::from([(graph, unique_graph)]);
        let relocated_graph = relocate_prop(&graph_file.1, &moves, None)?;
        let skin0 = relocate_prop(&skin0, &moves, Some(&unique_graph_link))?;
        files.push((unique_graph_link.to_ascii_lowercase(), relocated_graph));
        files.push((mesh_path, mesh));
        if let Some(m) = merged {
            files.push((m.skeleton_path.to_ascii_lowercase(), m.skeleton));
        }
        let skin0 = crate::forms::strip_gear_indicators(&skin0)?;
        if let Some((bytes, count)) = crate::gear_toggle::drive_by_parts(source, &form_drivers)? {
            drivers += count;
            files.push((source_path.to_owned(), bytes));
        }
        Ok(Ok(FormCycle {
            files,
            skin0,
            forms: swaps.len(),
            drivers,
            effects,
            sound_events,
            coverage,
        }))
    }

    pub(crate) fn with_form_cycle(
        &self,
        source: &[u8],
        source_path: &str,
        skin: u32,
        generated: Vec<u8>,
        wad_root: &Path,
    ) -> Result<(Vec<u8>, &'static str), ClassicError> {
        let started = std::time::Instant::now();
        match self.form_cycle(source, source_path, skin, &generated, wad_root) {
            Ok(Ok(plan)) => {
                for (path, bytes) in &plan.files {
                    let target = wad_root.join(path);
                    if let Some(dir) = target.parent() {
                        std::fs::create_dir_all(dir)?;
                    }
                    std::fs::write(&target, bytes)?;
                }
                info!(
                    alias = %self.alias,
                    skin,
                    forms = plan.forms,
                    drivers = plan.drivers,
                    effect_emitters = plan.effects,
                    form_sound_events = plan.sound_events,
                    idle_forms = plan.coverage.idle_forms,
                    material_parts = plan.coverage.material_parts,
                    part_copies = plan.coverage.part_copies,
                    model = ?plan.coverage.model,
                    files = ?plan.files.iter().map(|(path, _)| path.as_str()).collect::<Vec<_>>(),
                    bytes = plan.files.iter().map(|(_, bytes)| bytes.len()).sum::<usize>(),
                    elapsed_ms = super::reuse::ms_since(started),
                    "Ctrl+5 cycles the skin's forms in game"
                );
                let limits = &plan.coverage;
                if !limits.per_form_look.is_empty() || limits.script_states > 0 {
                    warn!(
                        alias = %self.alias,
                        skin,
                        per_form_look = ?limits.per_form_look,
                        script_states = limits.script_states,
                        "Some of this skin's form changes cannot follow Ctrl+5 and stay as the first form shows them"
                    );
                }
                Ok((plan.skin0, "added"))
            }
            Ok(Err(reason)) => Ok((generated, reason)),
            Err(e) => {
                warn!(
                    alias = %self.alias,
                    skin,
                    error = %e,
                    "In-game form cycling not added; the skin keeps its first form"
                );
                Ok((generated, "failed"))
            }
        }
    }
}
