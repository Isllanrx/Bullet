use std::path::Path;

use serde::{Deserialize, Serialize};

use super::plan::MAX_CHAMPIONS;
use crate::book_store;

const RECENT_FILE: &str = "recent_play.json";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentPlay {
    #[serde(default)]
    pub map_id: Option<u32>,
    #[serde(default)]
    pub champions: Vec<u32>,
}

impl RecentPlay {
    pub fn record(&mut self, map_id: Option<u32>, champion: Option<u32>) -> bool {
        let before = self.clone();
        if map_id.is_some() {
            self.map_id = map_id;
        }
        if let Some(id) = champion.filter(|id| *id > 0) {
            self.champions.retain(|known| *known != id);
            self.champions.insert(0, id);
            self.champions.truncate(MAX_CHAMPIONS);
        }
        *self != before
    }
}

#[must_use]
pub fn load(state_dir: &Path) -> RecentPlay {
    book_store::load(&state_dir.join(RECENT_FILE), "recent play")
}

pub fn save(state_dir: &Path, recent: &RecentPlay) {
    book_store::save(&state_dir.join(RECENT_FILE), recent, "recent play");
}
