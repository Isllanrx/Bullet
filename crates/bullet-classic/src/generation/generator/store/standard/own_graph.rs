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
        std::fs::write(wad_root.join(link.to_ascii_lowercase()), moved)?;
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
