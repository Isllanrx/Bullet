use super::*;
use bullet_inject::provider::on_disk::warm::{WarmOutcome, WarmReport, warm_plan};
use bullet_inject::wadalign::borrow::banks::donor_map;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(test)]
mod follow_tests;
mod plan;

#[cfg(test)]
mod global_tests;
#[cfg(test)]
mod tests;

use plan::{WARM_DEBOUNCE, WarmReason, WarmStep, WarmTracker, predicted_picks, same_build};

#[derive(Debug)]
pub(super) enum WarmEnd {
    Done(WarmReport),
    Cancelled { started: bool },
    Skipped(&'static str),
    Failed(String),
}

const STOP_GRACE: Duration = Duration::from_millis(250);

type WarmTask<'a> = Pin<Box<dyn Future<Output = WarmEnd> + Send + 'a>>;

#[derive(Clone, Default)]
struct Signals {
    token: CancellationToken,
    cancel: Arc<AtomicBool>,
    planning: Arc<AtomicBool>,
}

struct Running<'a> {
    key: ArmKey,
    signals: Signals,
    started: std::time::Instant,
    task: WarmTask<'a>,
}

pub(super) struct Finished {
    key: ArmKey,
    end: WarmEnd,
    elapsed: Duration,
}

pub(super) struct Ahead<'a> {
    pub(super) prefetch: bullet_app::prefetch::WadPrefetcher,
    tracker: WarmTracker,
    running: Option<Running<'a>>,
    taken_over: Option<(ArmKey, Arc<AtomicBool>)>,
    map: u32,
}

impl<'a> Ahead<'a> {
    pub(super) fn new() -> Self {
        Self {
            prefetch: bullet_app::prefetch::WadPrefetcher::new(),
            tracker: WarmTracker::default(),
            running: None,
            taken_over: None,
            map: donor_map(None),
        }
    }

    pub(super) fn plan_again(&mut self) {
        if self.tracker.plan_again() {
            self.cancel_running();
        }
    }

    fn follow_map(&mut self, map_id: Option<u32>) {
        let map = donor_map(map_id);
        if self.map == map {
            return;
        }
        debug!(
            from = self.map,
            to = map,
            "The next match loads another map; plans made ahead are made again under its rules"
        );
        self.map = map;
        self.plan_again();
    }

    fn runs_for(&self, pending: Option<ArmKey>) -> bool {
        let wanted = pending.map(|key| ArmKey {
            lobby: false,
            ..key
        });
        self.running.as_ref().is_some_and(|running| {
            wanted.is_some_and(|wanted| same_build(&wanted, &running.key))
                && !running.signals.cancel.load(Ordering::SeqCst)
        })
    }

    fn follow(
        &mut self,
        predicted: Option<ArmKey>,
        busy: bool,
        pending: Option<ArmKey>,
    ) -> WarmStep {
        if self.runs_for(pending) {
            return WarmStep::default();
        }
        let step = self.tracker.observe(predicted, busy);
        if step.cancel_running {
            self.cancel_running();
        }
        step
    }

    fn launch(&mut self, key: ArmKey, make: impl FnOnce(Signals) -> WarmTask<'a>) {
        let signals = Signals::default();
        let task = make(signals.clone());
        self.running = Some(Running {
            key,
            signals,
            started: std::time::Instant::now(),
            task,
        });
    }

    fn cancel_running(&self) {
        if let Some(running) = &self.running {
            running.signals.token.cancel();
            running.signals.cancel.store(true, Ordering::SeqCst);
        }
    }

    pub(super) async fn next_done(&mut self) -> Finished {
        let Some(running) = self.running.as_mut() else {
            return std::future::pending().await;
        };
        let end = running.task.as_mut().await;
        let finished = Finished {
            key: running.key,
            end,
            elapsed: running.started.elapsed(),
        };
        self.running = None;
        finished
    }

    pub(super) async fn stop(&mut self, arm: Option<ArmKey>) {
        self.prefetch.cancel();
        let arm = arm.map(|key| ArmKey {
            lobby: false,
            ..key
        });
        if let Some((_, cancel)) = self
            .taken_over
            .take_if(|(key, _)| !arm.is_some_and(|arm| same_build(&arm, key)))
        {
            cancel.store(true, Ordering::SeqCst);
        }
        if !self.tracker.stop() {
            return;
        }
        if let Some(running) = self.running.take_if(|running| {
            arm.is_some_and(|arm| same_build(&arm, &running.key))
                && running.signals.planning.load(Ordering::SeqCst)
        }) {
            info!(
                champ_id = running.key.champ_id,
                entry_id = ?running.key.entry_id,
                elapsed_ms = running.started.elapsed().as_millis(),
                "The arm wants the skin being warmed; the plan is finished for the arm instead of being started again"
            );
            self.tracker.finished(running.key, false);
            self.taken_over = Some((running.key, running.signals.cancel));
            return;
        }
        self.cancel_running();
        if let Some(running) = self.running.take() {
            let end = match tokio::time::timeout(STOP_GRACE, running.task).await {
                Ok(end) => end,
                Err(_) => {
                    warn!(
                        champ_id = running.key.champ_id,
                        entry_id = ?running.key.entry_id,
                        grace_ms = STOP_GRACE.as_millis(),
                        "Pick warm-up did not stop in time; it is dropped so the arm does not wait, and its blocking work ends at its next entry"
                    );
                    WarmEnd::Cancelled { started: true }
                }
            };
            log_end(running.key, &end, running.started.elapsed());
            self.tracker
                .finished(running.key, matches!(end, WarmEnd::Done(_)));
        }
    }
}

fn log_end(key: ArmKey, end: &WarmEnd, elapsed: Duration) {
    let elapsed_ms = u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX);
    let (champ_id, entry_id) = (key.champ_id, key.entry_id);
    match end {
        WarmEnd::Done(report) => info!(
            champ_id,
            entry_id = ?entry_id,
            elapsed_ms,
            entries = report.entries,
            placed = report.placed,
            hits = report.hits,
            misses = report.misses,
            own_ms = report.own_ms,
            reused = report.reused,
            kept = report.kept,
            staged = report.staged,
            learned = report.learned,
            outcome = "done",
            "Pick warm-up finished; the arm for this skin reuses its plan and its prepared game files"
        ),
        WarmEnd::Cancelled { started: true } => info!(
            champ_id,
            entry_id = ?entry_id,
            elapsed_ms,
            outcome = "cancelled",
            "Pick warm-up stopped: the selection changed or the real arm started"
        ),
        WarmEnd::Cancelled { started: false } => debug!(
            champ_id,
            entry_id = ?entry_id,
            "Pick warm-up dropped during its debounce"
        ),
        WarmEnd::Skipped(reason @ "already_warmed") => info!(
            champ_id,
            entry_id = ?entry_id,
            elapsed_ms,
            reason,
            outcome = "skipped",
            "Pick warm-up skipped"
        ),
        WarmEnd::Skipped(reason) => debug!(
            champ_id,
            entry_id = ?entry_id,
            reason,
            "Pick warm-up not needed"
        ),
        WarmEnd::Failed(error) => info!(
            champ_id,
            entry_id = ?entry_id,
            elapsed_ms,
            error = %error,
            outcome = "failed",
            "Pick warm-up failed; the arm computes the payloads itself"
        ),
    }
}

impl InjectionTrigger {
    pub(super) fn update_warm<'a>(
        &'a self,
        ahead: &mut Ahead<'a>,
        state: &bullet_core::state::AppState,
        busy: bool,
        pending: Option<ArmKey>,
    ) {
        ahead.follow_map(state.queue.as_ref().map(|queue| queue.map_id));
        if !state.lcu_connected {
            ahead.tracker.forget_warmed();
        }
        let predicted = ahead.tracker.next_of(&predicted_picks(state));
        let step = ahead.follow(predicted.map(|(key, _)| key), busy, pending);
        if let Some(key) = step.skipped {
            log_end(key, &WarmEnd::Skipped("already_warmed"), Duration::ZERO);
        }
        if let Some(key) = step.start {
            let reason = predicted.map_or(WarmReason::ChampSelect, |(_, reason)| reason);
            self.launch_warm(ahead, key, reason);
        }
    }

    pub(super) fn warm_finished<'a>(&'a self, ahead: &mut Ahead<'a>, done: Finished, busy: bool) {
        log_end(done.key, &done.end, done.elapsed);
        if matches!(done.end, WarmEnd::Failed(_)) {
            ahead.tracker.gave_up(done.key);
        }
        let warmed = matches!(done.end, WarmEnd::Done(_));
        let skipped = matches!(done.end, WarmEnd::Skipped(_));
        let state = self.state_rx.borrow();
        match ahead.tracker.finished(done.key, warmed) {
            Some(next) => {
                let reason = predicted_picks(&state)
                    .into_iter()
                    .find(|(key, _)| *key == next)
                    .map_or(WarmReason::ChampSelect, |(_, reason)| reason);
                self.launch_warm(ahead, next, reason);
            }
            None if skipped => ahead.tracker.retry_later(),
            None => self.update_warm(ahead, &state, busy, None),
        }
    }

    fn launch_warm<'a>(&'a self, ahead: &mut Ahead<'a>, key: ArmKey, reason: WarmReason) {
        ahead.launch(key, |signals| {
            Box::pin(self.warm_pick(key, reason, signals))
        });
    }

    async fn warm_pick(&self, key: ArmKey, reason: WarmReason, signals: Signals) -> WarmEnd {
        let Signals {
            token,
            cancel,
            planning,
        } = signals;
        tokio::select! {
            () = token.cancelled() => return WarmEnd::Cancelled { started: false },
            () = tokio::time::sleep(WARM_DEBOUNCE) => {}
        }
        if !bullet_platform::preferences::INJECTION.is_enabled() || !tools_ready(&self.paths) {
            return WarmEnd::Skipped("injection_unavailable");
        }
        let config = self.pipeline_config(self.effective_game_dir(None));
        if config.provider_kind != bullet_inject::provider::ProviderKind::OnDisk {
            return WarmEnd::Skipped("provider");
        }
        debug!(
            champ_id = key.champ_id,
            entry_id = ?key.entry_id,
            reason = ?reason,
            "Pick warm-up started: building this skin's payloads before the arm"
        );
        let collected = tokio::select! {
            mods = prepare::Prep::Warm.scope(self.collect_mods(key, false)) => mods,
            () = token.cancelled() => return WarmEnd::Cancelled { started: true },
        };
        let Some(mods) = collected else {
            return WarmEnd::Failed("nothing could be prepared".to_owned());
        };
        planning.store(true, Ordering::SeqCst);
        let plan = warm_plan(&config, &mods, cancel);
        tokio::pin!(plan);
        let result = tokio::select! {
            result = &mut plan => result,
            () = token.cancelled() => return WarmEnd::Cancelled { started: true },
        };
        match result {
            Ok(WarmOutcome::Done(report)) => WarmEnd::Done(report),
            Ok(WarmOutcome::PatchOnDisk) => WarmEnd::Skipped("patch_on_disk"),
            Err(bullet_inject::error::InjectError::Cancelled) => {
                WarmEnd::Cancelled { started: true }
            }
            Err(e) => WarmEnd::Failed(e.to_string()),
        }
    }
}

impl InjectionTrigger {
    pub(super) async fn stage_champions_ahead(&self, key: ArmKey) {
        let game_dir = self.effective_game_dir(None);
        if self.pipeline_config(game_dir.clone()).provider_kind
            != bullet_inject::provider::ProviderKind::OnDisk
        {
            return;
        }
        let champions: Vec<u32> = std::iter::once(key.champ_id)
            .chain(key.second.map(|(champion, _)| champion))
            .collect();
        let staged = tokio::task::spawn_blocking(move || {
            let game_running =
                ProcessFinder::find_any_process(&bullet_platform::game_version::GAME_EXES)
                    .ok()
                    .flatten()
                    .is_some();
            if game_running {
                return 0;
            }
            let wads: Vec<PathBuf> = champions
                .iter()
                .filter_map(|champion| {
                    bullet_classic::client_data::champion_alias(
                        &game_dir,
                        bullet_classic::builder::normalize_champion_id(*champion),
                    )
                })
                .map(|alias| {
                    game_dir
                        .join("DATA")
                        .join("FINAL")
                        .join("Champions")
                        .join(format!("{alias}.wad.client"))
                })
                .filter(|wad| wad.is_file())
                .collect();
            bullet_inject::wadalign::staging::stage_missing(&game_dir, &wads, &|| false)
        })
        .await;
        if let Err(e) = staged {
            warn!(error = %e, "The champion's game file was not prepared ahead; the arm prepares it itself");
        }
    }
}
