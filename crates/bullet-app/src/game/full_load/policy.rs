use bullet_platform::disk::DiskKind;

use super::plan::PlanEntry;

pub const MIB: u64 = 1024 * 1024;
pub const MIN_BUDGET_BYTES: u64 = 256 * MIB;
pub const RECHECK_EVERY_BYTES: u64 = 256 * MIB;
const GIB: f64 = 1024.0 * 1024.0 * 1024.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Done,
    Partial,
    Aborted,
    Skipped,
    NotNeeded,
}

impl Outcome {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Done => "done",
            Self::Partial => "partial",
            Self::Aborted => "aborted",
            Self::Skipped => "skipped",
            Self::NotNeeded => "not_needed",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    None,
    Memory,
    LeagueOpened,
    LeagueOpen,
    Ssd,
    GameDirUnknown,
    User,
    Shutdown,
    Window,
    NothingToRead,
    Budget,
}

impl Reason {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Memory => "memory",
            Self::LeagueOpened => "league_opened",
            Self::LeagueOpen => "league_open",
            Self::Ssd => "ssd",
            Self::GameDirUnknown => "game_dir_unknown",
            Self::User => "user",
            Self::Shutdown => "shutdown",
            Self::Window => "window",
            Self::NothingToRead => "nothing_to_read",
            Self::Budget => "budget",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Guard {
    pub game_dir_known: bool,
    pub disk: DiskKind,
    pub league_running: bool,
    pub budget: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Run { budget: u64 },
    Stop(Outcome, Reason),
}

#[must_use]
pub fn decide(guard: &Guard) -> Decision {
    if !guard.game_dir_known {
        return Decision::Stop(Outcome::Skipped, Reason::GameDirUnknown);
    }
    if guard.disk == DiskKind::SolidState {
        return Decision::Stop(Outcome::NotNeeded, Reason::Ssd);
    }
    if guard.league_running {
        return Decision::Stop(Outcome::Skipped, Reason::LeagueOpen);
    }
    if guard.budget < MIN_BUDGET_BYTES {
        return Decision::Stop(Outcome::Skipped, Reason::Memory);
    }
    Decision::Run {
        budget: guard.budget,
    }
}

#[must_use]
pub fn reserve_bytes(total_bytes: u64) -> u64 {
    let total_gb = total_bytes as f64 / GIB;
    (crate::prefetch::budget::reserve_gb(total_gb) * GIB) as u64
}

#[must_use]
pub fn budget_bytes(total_bytes: u64, avail_bytes: u64) -> u64 {
    let usable = avail_bytes
        .saturating_sub(reserve_bytes(total_bytes))
        .min(total_bytes / 2);
    if usable < MIN_BUDGET_BYTES { 0 } else { usable }
}

#[must_use]
pub fn select_greedy(entries: Vec<PlanEntry>, budget: u64) -> Vec<PlanEntry> {
    let mut used = 0u64;
    let mut selected: Vec<PlanEntry> = Vec::new();
    for entry in entries {
        let cost = entry.cost();
        if cost == 0 || used.saturating_add(cost) > budget {
            continue;
        }
        let whole_already = entry.toc_only
            && selected
                .iter()
                .any(|chosen| !chosen.toc_only && chosen.same_file(&entry));
        if whole_already {
            continue;
        }
        used += cost;
        selected.push(entry);
    }
    selected
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    Budget,
    Memory,
}

#[must_use]
pub fn should_stop(read: u64, budget: u64, avail_now: Option<u64>, reserve: u64) -> Option<Stop> {
    if read >= budget {
        return Some(Stop::Budget);
    }
    match avail_now {
        Some(avail) if avail < reserve => Some(Stop::Memory),
        _ => None,
    }
}

#[must_use]
pub fn percent(done: u64, total: u64) -> u8 {
    if total == 0 {
        return 0;
    }
    let value = u128::from(done.min(total)) * 100 / u128::from(total);
    u8::try_from(value).unwrap_or(100)
}

#[must_use]
pub fn eta_secs(done: u64, total: u64, elapsed_ms: u64) -> Option<u64> {
    if done == 0 || elapsed_ms == 0 || done >= total {
        return None;
    }
    let remaining = u128::from(total - done) * u128::from(elapsed_ms);
    let ms = remaining.div_ceil(u128::from(done));
    Some(u64::try_from(ms.div_ceil(1000)).unwrap_or(u64::MAX))
}

#[must_use]
pub fn mib_per_s(bytes: u64, elapsed_ms: u64) -> u64 {
    if elapsed_ms == 0 {
        return 0;
    }
    let rate = u128::from(bytes) * 1000 / u128::from(elapsed_ms) / u128::from(MIB);
    u64::try_from(rate).unwrap_or(u64::MAX)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Notice {
    LeagueOpened,
    LeagueOpen,
    Memory,
    Skipped,
}

#[must_use]
pub fn notice_for(outcome: Outcome, reason: Reason) -> Option<Notice> {
    match (outcome, reason) {
        (Outcome::Aborted, Reason::LeagueOpened) => Some(Notice::LeagueOpened),
        (Outcome::Skipped, Reason::LeagueOpen) => Some(Notice::LeagueOpen),
        (Outcome::Skipped, Reason::Memory) => Some(Notice::Memory),
        (Outcome::Skipped, Reason::User) => Some(Notice::Skipped),
        _ => None,
    }
}
