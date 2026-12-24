use super::*;

impl StandardChampion {
    pub(crate) fn skin_graph_key(&self, skin_bin: &[u8]) -> Result<Option<u32>, ClassicError> {
        let parsed = parse_prop_file(skin_bin).map_err(|e| ClassicError::Bin(e.to_string()))?;
        let Some(skin) = parsed
            .entries
            .iter()
            .find(|e| e.class_hash == SKIN_DATA_CLASS)
        else {
            return Ok(None);
        };
        let graph = field_value(
            &skin.body,
            &[
                prop_key_hash("skinAnimationProperties"),
                prop_key_hash("animationGraphData"),
            ],
        )
        .map_err(|e| ClassicError::Bin(e.to_string()))?;
        Ok(graph.and_then(|v| v.as_u32()))
    }

    pub(crate) fn skin_graph(&self, source: &[u8]) -> Result<Option<(String, u32)>, ClassicError> {
        let Some(graph) = self.skin_graph_key(source)? else {
            return Ok(None);
        };
        let parsed = parse_prop_file(source).map_err(|e| ClassicError::Bin(e.to_string()))?;
        for link in parsed
            .links
            .iter()
            .filter(|l| l.to_ascii_lowercase().contains("/animations/"))
        {
            let path = link.to_ascii_lowercase();
            let holds = match self
                .wad
                .read(wad_path_hash(&path))?
                .map(|b| parse_prop_file(&b))
            {
                Some(Ok(bin)) => bin.entries.iter().any(|e| e.key_hash == graph),
                Some(Err(e)) => {
                    debug!(alias = %self.alias, link = %path, error = %e, "Linked animation bin unreadable while looking for the skin's graph");
                    false
                }
                None => false,
            };
            if holds {
                return Ok(Some((path, graph)));
            }
        }
        Ok(None)
    }

    pub(crate) fn missing_clips(
        &self,
        source: &[u8],
        wad_root: &Path,
    ) -> Result<Option<(String, crate::clip_alias::AliasedGraph)>, ClassicError> {
        let base_key = prop_key_hash(&format!("Characters/{}/Animations/Skin0", self.alias));
        let Some((path, graph)) = self.skin_graph(source)? else {
            return Ok(None);
        };
        if graph == base_key {
            return Ok(None);
        }
        let main = self.alias.to_ascii_lowercase();
        let Some(base) = self.wad.read(wad_path_hash(&format!(
            "data/characters/{main}/animations/skin0.bin"
        )))?
        else {
            debug!(alias = %self.alias, "Missing clips not aliased: the default skin's graph is not in the game");
            return Ok(None);
        };
        let current = match std::fs::read(wad_root.join(&path)) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                match self.wad.read(wad_path_hash(&path))? {
                    Some(bytes) => bytes,
                    None => {
                        debug!(alias = %self.alias, graph = %path, "Missing clips not aliased: the skin's graph is not in the game");
                        return Ok(None);
                    }
                }
            }
            Err(e) => return Err(e.into()),
        };
        let spells = self
            .wad
            .read(wad_path_hash(&format!("data/characters/{main}/{main}.bin")))?
            .map(|record| crate::clip_alias::spell_names(&record))
            .unwrap_or_default();
        if spells.is_empty() {
            warn!(alias = %self.alias, "No spell names readable from the character record; missing spell clips are not aliased");
            return Ok(None);
        }
        Ok(
            crate::clip_alias::alias_missing_clips(&current, graph, &base, base_key, &spells)?
                .map(|aliased| (path, aliased)),
        )
    }

    pub(crate) fn with_missing_clips(
        &self,
        source: &[u8],
        skin: u32,
        wad_root: &Path,
    ) -> Result<usize, ClassicError> {
        match self.missing_clips(source, wad_root) {
            Ok(Some((path, (bytes, aliases)))) => {
                let target = wad_root.join(&path);
                if let Some(dir) = target.parent() {
                    std::fs::create_dir_all(dir)?;
                }
                std::fs::write(&target, bytes)?;
                info!(
                    alias = %self.alias,
                    skin,
                    graph = %path,
                    clips = ?aliases
                        .iter()
                        .map(|a| format!("{:08x}->{:08x} of {}", a.missing, a.variant, a.variants))
                        .collect::<Vec<_>>(),
                    "Clips the default skin's animations ask for now point at the skin's own version"
                );
                Ok(aliases.len())
            }
            Ok(None) => Ok(0),
            Err(e) => {
                warn!(
                    alias = %self.alias,
                    skin,
                    error = %e,
                    "Missing animation clips not aliased; the skin keeps the game's graph"
                );
                Ok(0)
            }
        }
    }
}
