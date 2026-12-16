use std::cell::Cell;
use std::time::Duration;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct AlignStats {
    pub calls: u64,
    pub mem_hits: u64,
    pub disk_hits: u64,
    pub misses: u64,
    pub zstd_attempts: u64,
    pub ldm_attempts: u64,
    pub too_large: u64,
    pub warm_hits: u64,
    pub compress: Duration,
    pub solve: Duration,
    pub verify: Duration,
}

thread_local! {
    static STATS: Cell<AlignStats> = Cell::new(AlignStats::default());
}

pub(super) fn record(update: impl FnOnce(&mut AlignStats)) {
    STATS.with(|cell| {
        let mut stats = cell.get();
        update(&mut stats);
        cell.set(stats);
    });
}

#[must_use]
pub fn take_align_stats() -> AlignStats {
    STATS.with(Cell::take)
}

#[must_use]
pub fn peek_align_stats() -> AlignStats {
    STATS.with(Cell::get)
}
