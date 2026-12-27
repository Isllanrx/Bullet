use std::collections::BTreeMap;

use super::*;

impl StandardChampion {
    pub(crate) fn with_own_graph(
        &self,
        source: &[u8],
        skin: u32,
        generated: Vec<u8>,
        wad_root: &Path,
    ) -> Result<Vec<u8>, ClassicError> {
        let Some((path, graph)) = self.skin_graph(source)? else {
            return Ok(generated);
        };
        let changed = wad_root.join(&path);
        let bytes = match std::fs::read(&changed) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(generated),
            Err(e) => return Err(e.into()),
        };
        if self.skin_graph_key(&generated)? != Some(graph) {
            debug!(alias = %self.alias, skin, graph = %path, "The skin already uses another graph; the changed one is not needed");
            std::fs::remove_file(&changed)?;
            return Ok(generated);
        }
        let own = prop_key_hash(&format!(
            "Characters/{}/Animations/BulletSkin{skin}",
            self.alias
        ));
        let link = format!(
            "DATA/Characters/{}/Animations/Skin{skin}_Bullet.bin",
            self.alias
        );
        let moves = BTreeMap::from([(graph, own)]);
        let moved = relocate_prop(&bytes, &moves, None)?;
        let skin0 = relocate_prop(&generated, &moves, Some(&link))?;
        let target = wad_root.join(link.to_ascii_lowercase());
        if let Some(dir) = target.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(&target, moved)?;
        std::fs::remove_file(&changed)?;
        info!(
            alias = %self.alias,
            skin,
            graph = %format!("{graph:08x}->{own:08x}"),
            file = %link,
            "The changed animation graph has its own name, so the game's copy cannot take its place"
        );
        Ok(skin0)
    }
}

#[cfg(test)]
mod tests {
    use bullet_wad::prop::tree::{self, Field};
    use bullet_wad::prop::{PropEntry, PropFile, serialize_prop_file};
    use bullet_wad::writer::{WadWriter, optimal_raw};

    use super::*;
    use crate::gear_toggle::{h, named};
    use crate::vfx_markers::{FIELD_LINK, embed, raw};

    fn bin(class: &str, key: u32, fields: Vec<Field>, links: &[&str]) -> Vec<u8> {
        serialize_prop_file(&PropFile {
            version: 3,
            links: links.iter().map(|link| (*link).to_owned()).collect(),
            entries: vec![PropEntry {
                class_hash: h(class),
                key_hash: key,
                body: tree::write_fields(&fields).expect("fields"),
            }],
        })
        .expect("bin")
    }

    #[test]
    fn a_graph_kept_in_another_characters_folder_still_gets_its_own_name() {
        let root = std::env::temp_dir().join(format!("bullet_own_graph_{}", std::process::id()));
        let champions = root.join("DATA").join("FINAL").join("Champions");
        std::fs::create_dir_all(&champions).expect("dirs");
        let path = "data/characters/abcpet/animations/skin1.bin";
        let graph = bin("AnimationGraphData", 7, Vec::new(), &[]);
        let link = raw(FIELD_LINK, 7u32.to_le_bytes().to_vec());
        let animation = embed(
            "skinAnimationProperties",
            vec![named("animationGraphData", link)],
        );
        let fields = vec![named("skinAnimationProperties", animation)];
        let skin = bin("SkinCharacterDataProperties", 1, fields, &[path]);
        let mut writer = WadWriter::default();
        writer.insert(
            wad_path_hash(path),
            optimal_raw(graph.clone()).expect("graph"),
        );
        std::fs::write(
            champions.join("Abc.wad.client"),
            writer.to_bytes().expect("wad"),
        )
        .expect("wad");
        let champion = StandardChampion::open(&root, "Abc").expect("open");
        let wad_root = root.join("mod");
        let changed = wad_root.join(path);
        std::fs::create_dir_all(changed.parent().expect("parent")).expect("dirs");
        std::fs::write(&changed, graph).expect("changed graph");

        champion
            .with_own_graph(&skin, 1, skin.clone(), &wad_root)
            .expect("moved");

        let moved = wad_root.join("data/characters/abc/animations/skin1_bullet.bin");
        assert!(moved.is_file() && !changed.exists());
        std::fs::remove_dir_all(&root).expect("clean");
    }
}
