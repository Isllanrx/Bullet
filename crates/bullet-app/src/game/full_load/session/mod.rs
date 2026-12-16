use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bullet_platform::disk::DiskKind;
use bullet_platform::full_load::{FullLoadDialog, FullLoadEvent, FullLoadPhase, FullLoadView};
use bullet_platform::memory::SystemMemory;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::task::{JoinError, JoinHandle};
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};

use super::GateGuard;
use super::policy::{self, Decision, MIB, Outcome, Reason, Stop};
use super::reader::{self, CHUNK_BYTES, DiskSource, Halt, Limits, ReadReport, Shared};

mod planning;

use planning::{Planned, plan_reads, probe};

const UI_EVERY: Duration = Duration::from_millis(100);
const WATCH_EVERY: Duration = Duration::from_millis(250);
const READY_CLOSES_AFTER: Duration = Duration::from_secs(10);

struct Summary {
    outcome: Outcome,
    reason: Reason,
    disk: DiskKind,
    memory: Option<SystemMemory>,
    budget: u64,
    planned: Option<Planned>,
    report: ReadReport,
    read_ms: u64,
}

fn gb(bytes: Option<u64>) -> String {
    bytes.map_or_else(
        || "unknown".to_owned(),
        |b| format!("{:.1}", b as f64 / (1024.0 * 1024.0 * 1024.0)),
    )
}

impl Summary {
    fn log(&self, started: Instant) {
        let planned = self.planned.as_ref();
        let avail_after = bullet_platform::memory::system_memory().map(|m| m.avail_bytes);
        info!(
            outcome = self.outcome.as_str(),
            reason = self.reason.as_str(),
            disk = self.disk.as_str(),
            files = self.report.files,
            planned_files = planned.map_or(0, |p| p.planned_files),
            selected_files = planned.map_or(0, |p| p.selected.len()),
            failed_files = self.report.failed_files,
            mib = self.report.bytes / MIB,
            planned_mib = planned.map_or(0, |p| p.planned_bytes / MIB),
            budget_mib = self.budget / MIB,
            elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            read_ms = self.read_ms,
            mib_per_s = policy::mib_per_s(self.report.bytes, self.read_ms),
            total_gb = %gb(self.memory.map(|m| m.total_bytes)),
            avail_before_gb = %gb(self.memory.map(|m| m.avail_bytes)),
            avail_after_gb = %gb(avail_after),
            map_id = planned.map(|p| p.map_id),
            champions = planned.map_or(0, |p| p.champions),
            first_error = self.report.first_error.as_deref(),
            "Full loading finished"
        );
    }
}

#[must_use]
pub fn outcome_of(report: &ReadReport, selected: usize) -> (Outcome, Reason) {
    match (report.halted, report.stop) {
        (Some(Halt::User), _) => (Outcome::Skipped, Reason::User),
        (Some(Halt::LeagueOpened), _) => (Outcome::Aborted, Reason::LeagueOpened),
        (Some(Halt::Shutdown), _) => (Outcome::Aborted, Reason::Shutdown),
        (None, Some(Stop::Memory)) => (Outcome::Partial, Reason::Memory),
        _ if report.files + report.failed_files < selected => (Outcome::Done, Reason::Budget),
        _ => (Outcome::Done, Reason::None),
    }
}

enum Tick<T> {
    Job(Result<T, JoinError>),
    Halt(Halt),
    EventsClosed,
    Refresh,
}

struct Window {
    dialog: FullLoadDialog,
    events: UnboundedReceiver<FullLoadEvent>,
    events_open: bool,
    open: bool,
    shared: Arc<Shared>,
    total: u64,
    reading_since: Option<Instant>,
}

impl Window {
    fn view(&self, phase: FullLoadPhase) -> FullLoadView {
        let done = self.shared.bytes();
        let elapsed = self.reading_since.map_or(0, |t| {
            u64::try_from(t.elapsed().as_millis()).unwrap_or(u64::MAX)
        });
        FullLoadView {
            phase,
            percent: policy::percent(done, self.total),
            done_mib: done / MIB,
            total_mib: self.total.div_ceil(MIB),
            eta_secs: policy::eta_secs(done, self.total, elapsed),
        }
    }

    fn close(&mut self) {
        if self.open {
            self.dialog.close();
            self.open = false;
        }
    }

    fn halt(&mut self, why: Halt) {
        self.shared.halt(why);
        self.close();
    }

    async fn drive<T>(
        &mut self,
        mut job: JoinHandle<T>,
        token: &CancellationToken,
    ) -> Result<T, JoinError> {
        let mut refresh = tokio::time::interval(UI_EVERY);
        let mut watch = tokio::time::interval(WATCH_EVERY);
        loop {
            let running = self.shared.halted().is_none();
            let tick = tokio::select! {
                done = &mut job => Tick::Job(done),
                () = token.cancelled(), if running => Tick::Halt(Halt::Shutdown),
                event = self.events.recv(), if self.events_open && running => match event {
                    Some(_) => Tick::Halt(Halt::User),
                    None => Tick::EventsClosed,
                },
                _ = watch.tick(), if running => {
                    if super::league_running() { Tick::Halt(Halt::LeagueOpened) } else { Tick::Refresh }
                }
                _ = refresh.tick(), if self.open => Tick::Refresh,
            };
            match tick {
                Tick::Job(done) => return done,
                Tick::Halt(why) => self.halt(why),
                Tick::EventsClosed => self.events_open = false,
                Tick::Refresh if self.open => {
                    let phase = if self.reading_since.is_some() {
                        FullLoadPhase::Reading
                    } else {
                        FullLoadPhase::Planning
                    };
                    self.dialog.show(self.view(phase));
                }
                Tick::Refresh => {}
            }
        }
    }

    async fn show_ready(&mut self, phase: FullLoadPhase, token: &CancellationToken) {
        if !self.open {
            return;
        }
        let mut view = self.view(phase);
        view.eta_secs = None;
        self.dialog.show(view);
        tokio::select! {
            () = token.cancelled() => {}
            _ = self.events.recv(), if self.events_open => {}
            () = tokio::time::sleep(READY_CLOSES_AFTER) => {}
        }
        self.close();
    }
}

pub(super) async fn run(
    game_dir: PathBuf,
    state_dir: PathBuf,
    token: CancellationToken,
    guard: GateGuard,
) {
    let started = Instant::now();
    let probe_dir = game_dir.clone();
    let (facts, memory) = match tokio::task::spawn_blocking(move || probe(&probe_dir)).await {
        Ok(probed) => probed,
        Err(e) => {
            warn!(error = %e, "Full loading could not inspect the game; Bullet carries on without it");
            return;
        }
    };
    let mut summary = Summary {
        outcome: Outcome::Skipped,
        reason: Reason::None,
        disk: facts.disk,
        memory,
        budget: facts.budget,
        planned: None,
        report: ReadReport::default(),
        read_ms: 0,
    };
    let budget = match policy::decide(&facts) {
        Decision::Run { budget } => budget,
        Decision::Stop(outcome, reason) => {
            drop(guard);
            finish(&mut summary, outcome, reason, started);
            return;
        }
    };
    let (events_tx, events) = tokio::sync::mpsc::unbounded_channel();
    let dialog = match FullLoadDialog::open(events_tx) {
        Ok(dialog) => dialog,
        Err(e) => {
            warn!(error = %e, "The full loading window could not open; the warm-up is skipped");
            drop(guard);
            finish(&mut summary, Outcome::Skipped, Reason::Window, started);
            return;
        }
    };
    let mut window = Window {
        dialog,
        events,
        events_open: true,
        open: true,
        shared: Arc::new(Shared::default()),
        total: 0,
        reading_since: None,
    };
    window.dialog.show(window.view(FullLoadPhase::Planning));

    let (plan_dir, plan_state) = (game_dir.clone(), state_dir);
    let plan_shared = Arc::clone(&window.shared);
    let planning = tokio::task::spawn_blocking(move || {
        plan_reads(&plan_dir, &plan_state, budget, &plan_shared)
    });
    let planned = match window.drive(planning, &token).await {
        Ok(Some(planned)) => planned,
        Ok(None) => {
            window.close();
            drop(guard);
            let halted = ReadReport {
                halted: window.shared.halted(),
                ..ReadReport::default()
            };
            let (outcome, reason) = outcome_of(&halted, 0);
            finish(&mut summary, outcome, reason, started);
            return;
        }
        Err(e) => {
            warn!(error = %e, "Full loading could not plan the game files");
            window.close();
            drop(guard);
            finish(
                &mut summary,
                Outcome::Skipped,
                Reason::NothingToRead,
                started,
            );
            return;
        }
    };
    window.total = planned.selected_bytes();
    let entries = planned.selected.clone();
    summary.planned = Some(planned);
    if window.shared.halted().is_none() && entries.is_empty() {
        window.close();
        drop(guard);
        finish(
            &mut summary,
            Outcome::Skipped,
            Reason::NothingToRead,
            started,
        );
        return;
    }

    let read_started = Instant::now();
    window.reading_since = Some(read_started);
    let shared = Arc::clone(&window.shared);
    let limits = Limits {
        budget,
        reserve: memory.map_or(0, |m| policy::reserve_bytes(m.total_bytes)),
        chunk: CHUNK_BYTES,
    };
    let reading = tokio::task::spawn_blocking(move || {
        let mut avail = || bullet_platform::memory::system_memory().map(|m| m.avail_bytes);
        reader::read_all(
            &entries,
            &game_dir,
            &DiskSource,
            &shared,
            limits,
            &mut avail,
        )
    });
    let report = window.drive(reading, &token).await.unwrap_or_else(|e| {
        warn!(error = %e, "The full loading reader stopped unexpectedly");
        ReadReport {
            halted: window.shared.halted(),
            ..ReadReport::default()
        }
    });
    summary.read_ms = u64::try_from(read_started.elapsed().as_millis()).unwrap_or(u64::MAX);
    let selected = summary.planned.as_ref().map_or(0, |p| p.selected.len());
    let (outcome, reason) = outcome_of(&report, selected);
    super::mark_covered(report.covered.iter().cloned());
    summary.report = report;
    drop(guard);
    finish(&mut summary, outcome, reason, started);
    match outcome {
        Outcome::Done => window.show_ready(FullLoadPhase::Done, &token).await,
        Outcome::Partial => window.show_ready(FullLoadPhase::Partial, &token).await,
        _ => window.close(),
    }
}

fn finish(summary: &mut Summary, outcome: Outcome, reason: Reason, started: Instant) {
    summary.outcome = outcome;
    summary.reason = reason;
    summary.log(started);
    if let Some(notice) = policy::notice_for(outcome, reason) {
        super::deliver(notice);
    }
}
