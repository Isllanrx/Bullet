use crate::build::wadalign::borrow::banks::audit::BankAudit;
use crate::build::wadalign::plan::ModEntry;
use crate::build::wadalign::stats::entry_name;
use std::collections::HashSet;

#[derive(Debug, Default, Clone)]
pub struct PatchStats {
    pub entries: usize,
    pub placed: usize,
    pub own: usize,
    pub borrowed: usize,
    pub redirects: usize,
    pub skin0_slots: usize,
    pub base_look: bool,
    pub rewritten: usize,
    pub dropped: usize,
    pub unplaced: Vec<String>,
    pub short_of_donors: bool,
    pub unreferenced: Vec<String>,
    pub outcomes: Vec<String>,
    pub bank_risks: BankAudit,
}

pub fn entry_outcomes(entries: &[ModEntry], in_game: &HashSet<u64>) -> Vec<String> {
    entries
        .iter()
        .map(|e| {
            let state = if in_game.contains(&e.hash) {
                "in"
            } else {
                "OUT"
            };
            format!("{state} {} ({} B)", entry_name(e), e.uncompressed_size)
        })
        .collect()
}

pub fn report_unplaced(
    entries: &[ModEntry],
    overflow: &[usize],
    in_game: &HashSet<u64>,
) -> Vec<String> {
    let mut unplaced: Vec<(usize, String)> = overflow
        .iter()
        .filter_map(|i| entries.get(*i))
        .filter(|e| !in_game.contains(&e.hash))
        .map(|e| (e.uncompressed_size, entry_name(e)))
        .collect();
    unplaced.sort_unstable_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    unplaced.dedup();
    unplaced
        .iter()
        .map(|(size, name)| format!("{name} ({size} B)"))
        .collect()
}
