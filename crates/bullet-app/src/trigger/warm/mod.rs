use super::*;
use bullet_inject::provider::on_disk::warm::{WarmOutcome, WarmReport, warm_plan, warm_spare};
use bullet_inject::wadalign::borrow::banks::donor_map;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(test)]
mod follow_tests;
mod library;
mod plan;
mod report;

#[cfg(test)]
mod global_tests;
#[cfg(test)]
mod tests;

use library::Library;
use plan::{
    WARM_DEBOUNCE, WarmReason, WarmStep, WarmTracker, predicted_picks, same_build, settle_left,
};
use report::log_end;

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
    hurry: CancellationToken,
}

impl Signals {
    async fn wait(&self, settle: Duration) -> bool {
        let ready = async {
            tokio::select! {
                () = self.hurry.cancelled() => {}
                () = tokio::time::sleep(settle) => {}
            }
            tokio::time::sleep(WARM_DEBOUNCE).await;
        };
        tokio::select! {
            () = self.token.cancelled() => false,
            () = ready => true,
        }
    }
}

struct Running<'a> {
    key: ArmKey,
    spare: bool,
    signals: Signals,
    started: std::time::Instant,
    task: WarmTask<'a>,
}

pub(super) struct Finished {
    key: ArmKey,
    spare: bool,
    end: WarmEnd,
    elapsed: Duration,
}

pub(super) struct Ahead<'a> {
    pub(super) prefetch: bullet_app::prefetch::WadPrefetcher,
    tracker: WarmTracker,
    running: Option<Running<'a>>,
    taken_over: Option<(ArmKey, Arc<AtomicBool>)>,
    map: u32,
    connected: Option<std::time::Instant>,
    library: Library,
}

impl<'a> Ahead<'a> {
    pub(super) fn new() -> Self {
        Self {
            prefetch: bullet_app::prefetch::WadPrefetcher::new(),
            tracker: WarmTracker::default(),
            running: None,
            taken_over: None,
            map: donor_map(None),
            connected: None,
            library: Library::default(),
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
            spare: false,
            signals,
            started: std::time::Instant::now(),
            task,
        });
    }

    fn hurry(&self, wanted: Option<(ArmKey, WarmReason)>) {
        if let Some(running) = &self.running
            && wanted.is_some_and(|(key, reason)| key == running.key && !reason.waits())
        {
            running.signals.hurry.cancel();
        }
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
            spare: running.spare,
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
            let done = matches!(end, WarmEnd::Done(_));
            if running.spare {
                self.tracker.finished_spare(running.key, done);
            } else {
                self.tracker.finished(running.key, done);
            }
        }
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
        if state.lcu_connected {
            ahead.connected.get_or_insert_with(std::time::Instant::now);
        } else {
            ahead.connected = None;
            ahead.tracker.forget_warmed();
        }
        let mut picks = predicted_picks(state);
        picks.extend(ahead.library.picks(&self.paths.mod_roots, state));
        if ahead.library.take_changed() {
            ahead.tracker.forget_warmed();
        }
        let predicted = ahead.tracker.next_of(&picks);
        let step = ahead.follow(predicted.map(|(key, _)| key), busy, pending);
        ahead.hurry(predicted);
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
        let state = self.state_rx.borrow().clone();
        let next = if done.spare {
            ahead.tracker.finished_spare(done.key, warmed)
        } else {
            ahead.tracker.finished(done.key, warmed)
        };
        match next {
            Some(next) => {
                let reason = predicted_picks(&state)
                    .into_iter()
                    .chain(ahead.library.known())
                    .find(|(key, _)| *key == next)
                    .map_or(WarmReason::ChampSelect, |(_, reason)| reason);
                self.launch_warm(ahead, next, reason);
            }
            None if skipped => ahead.tracker.retry_later(),
            None => self.update_warm(ahead, &state, busy, None),
        }
    }

    fn launch_warm<'a>(&'a self, ahead: &mut Ahead<'a>, key: ArmKey, reason: WarmReason) {
        let connected_for = ahead.connected.map(|since| since.elapsed());
        let settle = settle_left(reason, connected_for.unwrap_or_default());
        let alone = (reason == WarmReason::Spare)
            .then(|| ahead.library.selection_of(key))
            .flatten();
        let spare = alone.is_some();
        ahead.launch(key, |signals| {
            Box::pin(async move {
                if !signals.wait(settle).await {
                    return WarmEnd::Cancelled { started: false };
                }
                self.warm_pick(key, reason, alone, signals).await
            })
        });
        if let Some(running) = &mut ahead.running {
            running.spare = spare;
        }
    }

    async fn warm_pick(
        &self,
        key: ArmKey,
        reason: WarmReason,
        alone: Option<bullet_core::mods::ModSelection>,
        signals: Signals,
    ) -> WarmEnd {
        let Signals {
            token,
            cancel,
            planning,
            ..
        } = signals;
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
        let spare = alone.is_some();
        let preparing =
            prepare::Prep::Warm.stoppable(Arc::clone(&cancel), self.mods_to_warm(key, alone));
        let collected = tokio::select! {
            mods = preparing => mods,
            () = token.cancelled() => return WarmEnd::Cancelled { started: true },
        };
        let Some(mods) = collected else {
            return WarmEnd::Failed("nothing could be prepared".to_owned());
        };
        planning.store(true, Ordering::SeqCst);
        let plan = async {
            if spare {
                warm_spare(&config, &mods, cancel).await
            } else {
                warm_plan(&config, &mods, cancel).await
            }
        };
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
