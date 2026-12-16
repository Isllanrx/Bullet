use std::path::Path;

use bullet_platform::disk::DiskKind;
use bullet_platform::memory::SystemMemory;
use tracing::warn;

use super::super::plan::{Listing, PlanEntry, PlanInput, plan};
use super::super::policy::{self, Guard};
use super::super::reader::Shared;

const DEFAULT_MAP: u32 = 11;

pub(super) struct Planned {
    pub(super) map_id: u32,
    pub(super) champions: usize,
    pub(super) planned_files: usize,
    pub(super) planned_bytes: u64,
    pub(super) selected: Vec<PlanEntry>,
}

impl Planned {
    pub(super) fn selected_bytes(&self) -> u64 {
        self.selected.iter().map(PlanEntry::cost).sum()
    }
}

pub(super) fn probe(game_dir: &Path) -> (Guard, Option<SystemMemory>) {
    let game_dir_known = game_dir.join("DATA").join("FINAL").is_dir();
    let disk = if game_dir_known {
        bullet_platform::disk::disk_kind(game_dir)
    } else {
        DiskKind::Unknown
    };
    let memory = bullet_platform::memory::system_memory();
    let guard = Guard {
        game_dir_known,
        disk,
        league_running: game_dir_known && super::super::league_running(),
        budget: memory.map_or(0, |m| policy::budget_bytes(m.total_bytes, m.avail_bytes)),
    };
    (guard, memory)
}

fn champion_aliases(game_dir: &Path, ids: &[u32]) -> Vec<String> {
    if ids.is_empty() {
        return Vec::new();
    }
    match bullet_classic::client_data::ClientGameData::for_game(game_dir)
        .and_then(|data| data.champion_aliases())
    {
        Ok(aliases) => ids
            .iter()
            .filter_map(|id| aliases.get(id).cloned())
            .collect(),
        Err(e) => {
            warn!(error = %e, "Recent champions could not be named; full loading skips them");
            Vec::new()
        }
    }
}

pub(super) fn plan_reads(
    game_dir: &Path,
    state_dir: &Path,
    budget: u64,
    shared: &Shared,
) -> Option<Planned> {
    let go_on = || shared.halted().is_none().then_some(());
    let listing = Listing::scan(game_dir);
    go_on()?;
    let recent = super::super::recent::load(state_dir);
    let champions = champion_aliases(game_dir, &recent.champions);
    go_on()?;
    let locale = bullet_classic::loading_name::client_locale(game_dir);
    let map_id = recent.map_id.unwrap_or(DEFAULT_MAP);
    let input = PlanInput {
        map_id,
        locale: locale.as_deref(),
        champions: &champions,
    };
    let planned = plan(&listing, &input);
    go_on()?;
    Some(Planned {
        map_id,
        champions: champions.len(),
        planned_files: planned.len(),
        planned_bytes: planned.iter().map(PlanEntry::cost).sum(),
        selected: policy::select_greedy(planned, budget),
    })
}

#[cfg(test)]
mod tests {
    use super::super::super::reader::{Halt, Shared};
    use super::plan_reads;

    #[test]
    fn a_halted_full_load_stops_planning_at_the_next_step() {
        let dir = std::env::temp_dir().join(format!("bullet_fl_plan_{}", std::process::id()));
        let running = Shared::default();
        assert!(plan_reads(&dir, &dir, 1 << 30, &running).is_some());
        let halted = Shared::default();
        halted.halt(Halt::LeagueOpened);
        assert!(plan_reads(&dir, &dir, 1 << 30, &halted).is_none());
    }
}
