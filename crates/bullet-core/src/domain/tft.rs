use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TftCategory {
    Tactician,
    Boom,
    Portal,
    Arena,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TftSwap {
    pub donor_id: u32,
    pub donor_path: String,
    pub target_id: u32,
    pub target_path: String,
    pub name: String,
}

impl TftSwap {
    #[must_use]
    pub fn normalized(mut self) -> Option<Self> {
        let donor = sanitize_tft_path(&self.donor_path)?;
        let target = sanitize_tft_path(&self.target_path)?;
        if donor == target {
            return None;
        }
        self.donor_path = donor;
        self.target_path = target;
        self.name = self.name.trim().chars().take(80).collect();
        Some(self)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TftLoadout {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tactician: Option<TftSwap>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boom: Option<TftSwap>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub portal: Option<TftSwap>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arena: Option<TftSwap>,
}

impl TftLoadout {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.tactician.is_none()
            && self.boom.is_none()
            && self.portal.is_none()
            && self.arena.is_none()
    }

    #[must_use]
    pub fn normalized(self) -> Self {
        Self {
            tactician: self.tactician.and_then(TftSwap::normalized),
            boom: self.boom.and_then(TftSwap::normalized),
            portal: self.portal.and_then(TftSwap::normalized),
            arena: self.arena.and_then(TftSwap::normalized),
        }
    }

    #[must_use]
    pub fn fingerprint(&self) -> u64 {
        if self.is_empty() {
            return 0;
        }
        let mut h = DefaultHasher::new();
        self.hash(&mut h);
        h.finish().max(1)
    }
}

fn sanitize_tft_path(raw: &str) -> Option<String> {
    let clean = raw
        .trim()
        .replace('\\', "/")
        .trim_start_matches('/')
        .to_ascii_lowercase();
    if clean.is_empty()
        || clean.len() > 260
        || clean.contains("..")
        || !clean.starts_with("data/")
        || !clean
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'_' | b'-' | b'.'))
    {
        return None;
    }
    Some(clean)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loadout_normalizes_and_fingerprints_valid_swaps() {
        let swap = TftSwap {
            donor_id: 1,
            donor_path: "DATA\\Characters\\PetTFTAvatar\\Skins\\Skin1.bin".into(),
            target_id: 2,
            target_path: "/data/characters/petpenguknight/skins/skin1.bin".into(),
            name: "  Pengu Knight  ".into(),
        };
        let loadout = TftLoadout {
            tactician: Some(swap),
            ..TftLoadout::default()
        }
        .normalized();
        assert!(!loadout.is_empty());
        assert_ne!(loadout.fingerprint(), 0);
        assert_eq!(
            loadout.tactician.as_ref().expect("swap").donor_path,
            "data/characters/pettftavatar/skins/skin1.bin"
        );
        assert_eq!(
            loadout.tactician.as_ref().expect("swap").name,
            "Pengu Knight"
        );

        let hostile = TftSwap {
            donor_id: 1,
            donor_path: "data/../evil.bin".into(),
            target_id: 2,
            target_path: "data/characters/petpenguknight/skins/skin1.bin".into(),
            name: "bad".into(),
        };
        assert!(hostile.normalized().is_none());
    }
}
