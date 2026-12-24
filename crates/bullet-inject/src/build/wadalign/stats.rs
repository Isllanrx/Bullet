use super::plan::ModEntry;
use bullet_wad::align::{
    AlignError, AlignStats, peek_align_stats, rearm_cache_warnings, take_align_stats,
};
use std::cell::RefCell;
use std::collections::HashSet;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use tracing::debug;

#[derive(Debug, Clone, Copy)]
pub enum Step {
    Mods,
    GameIndex,
    Decode,
    HostIndex,
    Own,
    Refs,
    Pool,
    Borrow,
    Rewrite,
    Skin0,
    Bins,
    Downscale,
    WritePlan,
}

const STEPS: usize = Step::WritePlan as usize + 1;

#[derive(Debug, Clone, Copy)]
pub enum Failure {
    PayloadDecode,
    SlotHead,
    AlignSize,
    AlignHash,
    AlignOther,
    GuardRead,
    BinParse,
    GameRead,
}

const FAILURES: usize = Failure::GameRead as usize + 1;
const TOP_OWN: usize = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryCost {
    pub name: String,
    pub usz: usize,
    pub attempts: u64,
    pub ms: u64,
}

impl std::fmt::Display for EntryCost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} {}B a={} {}ms",
            self.name, self.usz, self.attempts, self.ms
        )
    }
}

#[derive(Debug, Default, Clone)]
pub struct PlanStats {
    steps: [Duration; STEPS],
    failures: [u64; FAILURES],
    pub wads_scanned: u64,
    pub slot_mem_hits: u64,
    pub slot_disk_hits: u64,
    pub toc_reads: u64,
    pub satisfied: u64,
    pub own: u64,
    pub overflow: u64,
    pub donors: u64,
    pub banks: u64,
    pub borrowed: u64,
    pub skipped: u64,
    pub rewritten: u64,
    pub payload_decodes: u64,
    pub payload_decode: Duration,
    pub slot_head_reads: u64,
    pub slot_tries: u64,
    pub slot_rejects: u64,
    pub guard_reads: u64,
    pub align: AlignStats,
    pub top_own: Vec<EntryCost>,
}

fn ms(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

impl PlanStats {
    #[must_use]
    pub fn step_ms(&self, step: Step) -> u64 {
        ms(self.steps[step as usize])
    }

    #[must_use]
    pub fn failures(&self, kind: Failure) -> u64 {
        self.failures[kind as usize]
    }

    #[must_use]
    pub fn top_own_line(&self) -> String {
        let parts: Vec<String> = self.top_own.iter().map(ToString::to_string).collect();
        parts.join("; ")
    }
}

pub fn own_cost(entry: &ModEntry, before: AlignStats, spent: Duration) {
    let now = peek_align_stats();
    let attempts = (now.zstd_attempts + now.ldm_attempts)
        .saturating_sub(before.zstd_attempts + before.ldm_attempts);
    let cost = EntryCost {
        name: entry_name(entry),
        usz: entry.uncompressed_size,
        attempts,
        ms: ms(spent),
    };
    record(|s| {
        let at = s.top_own.partition_point(|c| c.ms >= cost.ms);
        if at < TOP_OWN {
            s.top_own.insert(at, cost);
            s.top_own.truncate(TOP_OWN);
        }
    });
}

macro_rules! plan_line {
    ($level:ident, $s:expr, $($rest:tt)+) => {
        tracing::$level!(
            target: "bullet_inject::provider::on_disk",
            step = "plan_patch",
            mods_ms = $s.step_ms(Step::Mods),
            game_index_ms = $s.step_ms(Step::GameIndex),
            decode_ms = $s.step_ms(Step::Decode),
            host_index_ms = $s.step_ms(Step::HostIndex),
            own_ms = $s.step_ms(Step::Own),
            refs_ms = $s.step_ms(Step::Refs),
            pool_ms = $s.step_ms(Step::Pool),
            borrow_ms = $s.step_ms(Step::Borrow),
            rewrite_ms = $s.step_ms(Step::Rewrite),
            skin0_ms = $s.step_ms(Step::Skin0),
            bins_ms = $s.step_ms(Step::Bins),
            downscale_ms = $s.step_ms(Step::Downscale),
            write_plan_ms = $s.step_ms(Step::WritePlan),
            wads_scanned = $s.wads_scanned,
            slot_mem_hits = $s.slot_mem_hits,
            slot_disk_hits = $s.slot_disk_hits,
            toc_reads = $s.toc_reads,
            satisfied = $s.satisfied,
            own = $s.own,
            overflow = $s.overflow,
            donors = $s.donors,
            banks = $s.banks,
            borrowed = $s.borrowed,
            skipped = $s.skipped,
            rewritten = $s.rewritten,
            payload_decodes = $s.payload_decodes,
            payload_decode_ms = ms($s.payload_decode),
            slot_head_reads = $s.slot_head_reads,
            slot_tries = $s.slot_tries,
            slot_rejects = $s.slot_rejects,
            guard_reads = $s.guard_reads,
            align_calls = $s.align.calls,
            chunk_mem_hits = $s.align.mem_hits,
            chunk_disk_hits = $s.align.disk_hits,
            chunk_misses = $s.align.misses,
            zstd_attempts = $s.align.zstd_attempts,
            ldm_attempts = $s.align.ldm_attempts,
            align_too_large = $s.align.too_large,
            compress_ms = ms($s.align.compress),
            solve_ms = ms($s.align.solve),
            verify_ms = ms($s.align.verify),
            warm_hits = $s.align.warm_hits,
            top_own = %$s.top_own_line(),
            payload_decode_failures = $s.failures(Failure::PayloadDecode),
            slot_head_failures = $s.failures(Failure::SlotHead),
            align_size_errors = $s.failures(Failure::AlignSize),
            align_hash_errors = $s.failures(Failure::AlignHash),
            align_other_errors = $s.failures(Failure::AlignOther),
            guard_read_failures = $s.failures(Failure::GuardRead),
            bin_parse_failures = $s.failures(Failure::BinParse),
            game_read_failures = $s.failures(Failure::GameRead),
            $($rest)+
        )
    };
}

impl PlanStats {
    pub fn log_planned(&self, elapsed_ms: u64, slots: usize, wads: usize) {
        plan_line!(
            info,
            self,
            elapsed_ms,
            slots,
            wads,
            "on-disk step done: patch planned"
        );
    }

    pub fn log_failed(&self, elapsed_ms: u64, error: &dyn std::fmt::Display) {
        plan_line!(
            error,
            self,
            elapsed_ms,
            err = %error,
            "on-disk step failed: the patch could not be planned"
        );
    }
}

thread_local! {
    static CURRENT: RefCell<PlanStats> = RefCell::new(PlanStats::default());
}

pub fn begin() {
    let _ = take_align_stats(); // ignore-ok: counters left on this pooled thread by earlier work are discarded
    record(|s| *s = PlanStats::default());
    rearm_cache_warnings();
    super::host_index::CACHE_WRITE_WARNED.store(false, Ordering::Relaxed);
    super::write::HOLD_READ_WARNED.store(false, Ordering::Relaxed);
}

#[must_use]
pub fn finish() -> PlanStats {
    let mut stats = PlanStats::default();
    record(|s| stats = std::mem::take(s));
    stats.align = take_align_stats();
    stats
}

pub fn record(update: impl FnOnce(&mut PlanStats)) {
    CURRENT.with(|cell| {
        if let Ok(mut stats) = cell.try_borrow_mut() {
            update(&mut stats);
        }
    });
}

pub fn add_time(step: Step, spent: Duration) {
    record(|s| s.steps[step as usize] += spent);
}

pub fn failed(kind: Failure) -> bool {
    let mut first = false;
    record(|s| {
        s.failures[kind as usize] += 1;
        first = s.failures[kind as usize] == 1;
    });
    first
}

#[must_use]
pub fn failures_so_far(kind: Failure) -> u64 {
    CURRENT.with_borrow(|s| s.failures(kind))
}

pub struct Clock(Instant);

impl Clock {
    #[must_use]
    pub fn start() -> Self {
        Self(Instant::now())
    }

    pub fn lap(&mut self, step: Step) {
        let now = Instant::now();
        add_time(step, now.duration_since(self.0));
        self.0 = now;
    }
}

pub fn decode_payload(data: &[u8]) -> Option<Vec<u8>> {
    let started = Instant::now();
    let decoded = zstd::decode_all(data);
    record(|s| {
        s.payload_decodes += 1;
        s.payload_decode += started.elapsed();
    });
    match decoded {
        Ok(bytes) => Some(bytes),
        Err(e) => {
            if failed(Failure::PayloadDecode) {
                debug!(bytes = data.len(), error = %e, "Mod entry payload not decodable; the entry is left out of planning");
            }
            None
        }
    }
}

pub fn parsed<T, E: std::fmt::Display>(result: Result<T, E>) -> Option<T> {
    match result {
        Ok(value) => Some(value),
        Err(e) => {
            if failed(Failure::BinParse) {
                debug!(error = %e, "Mod BIN does not parse; its references are not followed, later failures are only counted");
            }
            None
        }
    }
}

pub fn aligned(result: Result<Vec<u8>, AlignError>) -> Option<Vec<u8>> {
    let e = match result {
        Ok(chunk) => return Some(chunk),
        Err(e) => e,
    };
    let kind = match e {
        AlignError::UncompressedTooLarge { .. }
        | AlignError::PayloadTooLarge { .. }
        | AlignError::RawTooLarge { .. } => Failure::AlignSize,
        AlignError::HashMismatch { .. } | AlignError::DecodeMismatch => Failure::AlignHash,
        _ => Failure::AlignOther,
    };
    if failed(kind) {
        debug!(error = %e, kind = ?kind, "First slot alignment failure of this kind; later ones are only counted");
    }
    None
}

#[derive(Debug, Default, Clone)]
pub struct PatchStats {
    pub entries: usize,
    pub placed: usize,
    pub own: usize,
    pub borrowed: usize,
    pub redirects: usize,
    pub skin0_slots: usize,
    pub rewritten: usize,
    pub dropped: usize,
    pub unplaced: Vec<String>,
    pub outcomes: Vec<String>,
    pub bank_risks: super::borrow::banks::audit::BankAudit,
}

pub(super) fn entry_name(e: &ModEntry) -> String {
    if e.path.is_empty() {
        format!("{:016x}", e.hash)
    } else {
        e.path.clone()
    }
}

pub(super) fn entry_outcomes(entries: &[ModEntry], in_game: &HashSet<u64>) -> Vec<String> {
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

pub(super) fn report_unplaced(
    entries: &[ModEntry],
    overflow: &[usize],
    in_game: &HashSet<u64>,
) -> Vec<String> {
    if overflow.is_empty() {
        return Vec::new();
    }
    let mut unplaced: Vec<(usize, String)> = overflow
        .iter()
        .filter_map(|i| entries.get(*i))
        .filter(|e| !in_game.contains(&e.hash))
        .map(|e| (e.uncompressed_size, entry_name(e)))
        .collect();
    if unplaced.is_empty() {
        return Vec::new();
    }
    unplaced.sort_unstable_by_key(|(size, _)| std::cmp::Reverse(*size));
    unplaced
        .iter()
        .map(|(size, name)| format!("{name} ({size} B)"))
        .collect()
}

#[cfg(test)]
#[path = "plan_tests/stats.rs"]
mod tests;
