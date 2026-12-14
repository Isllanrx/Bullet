use std::path::PathBuf;

pub const MIN_BUDGET_BYTES: u64 = 64 * 1024 * 1024;
pub const MAX_BUDGET_BYTES: u64 = 16 * 1024 * 1024 * 1024;
const GIB: f64 = 1024.0 * 1024.0 * 1024.0;

#[must_use]
pub fn reserve_gb(total_gb: f64) -> f64 {
    if total_gb <= 8.0 {
        3.5
    } else if total_gb <= 16.0 {
        4.5
    } else {
        6.0
    }
}

#[must_use]
pub fn budget_bytes(total_gb: f64, avail_gb: f64) -> u64 {
    let usable_gb = (avail_gb - reserve_gb(total_gb)).max(0.0);
    let raw = (usable_gb * GIB) as u64;
    if raw < MIN_BUDGET_BYTES {
        0
    } else {
        raw.min(MAX_BUDGET_BYTES)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrefetchEntry {
    pub path: PathBuf,
    pub size: u64,
}

#[must_use]
pub fn select_within_budget(entries: Vec<PrefetchEntry>, budget: u64) -> Vec<PrefetchEntry> {
    if budget < MIN_BUDGET_BYTES {
        return Vec::new();
    }
    let mut selected = Vec::new();
    let mut used = 0u64;
    for entry in entries {
        if entry.size == 0 {
            continue;
        }
        if used.saturating_add(entry.size) <= budget {
            used = used.saturating_add(entry.size);
            selected.push(entry);
        }
    }
    selected
}

#[must_use]
pub fn reverse_for_standby_fifo(mut selected: Vec<PrefetchEntry>) -> Vec<PrefetchEntry> {
    selected.reverse();
    selected
}
