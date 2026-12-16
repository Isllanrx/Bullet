use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;

use slint::ComponentHandle;
use tokio::sync::mpsc::UnboundedSender;
use tracing::{debug, warn};

use super::runtime;
use super::views::{FullLoadState, FullLoadWindow};
use crate::error::PlatformError;
use crate::i18n::{Text, fill};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FullLoadEvent {
    Skip,
    Close,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FullLoadPhase {
    #[default]
    Planning,
    Reading,
    Done,
    Partial,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FullLoadView {
    pub phase: FullLoadPhase,
    pub percent: u8,
    pub done_mib: u64,
    pub total_mib: u64,
    pub eta_secs: Option<u64>,
}

pub struct FullLoadDialog {
    window: slint::Weak<FullLoadWindow>,
    update_failed: AtomicBool,
}

impl FullLoadDialog {
    pub fn open(events: UnboundedSender<FullLoadEvent>) -> Result<Self, PlatformError> {
        let (created_tx, created_rx) = mpsc::channel();
        runtime::run_on_ui(move || {
            let created = create(events).map(|window| window.as_weak());
            if created_tx.send(created).is_err() {
                debug!("Nobody is waiting for the full loading window any more");
            }
        })?;
        let window = created_rx
            .recv()
            .map_err(|_| PlatformError::Window("the full loading window was never created".into()))?
            .map_err(|e| PlatformError::Window(format!("the full loading window failed: {e}")))?;
        Ok(Self {
            window,
            update_failed: AtomicBool::new(false),
        })
    }

    pub fn show(&self, view: FullLoadView) {
        let shown = self
            .window
            .upgrade_in_event_loop(move |w| apply(&w, crate::i18n::text(), &view));
        if let Err(e) = shown {
            if self.update_failed.swap(true, Ordering::Relaxed) {
                debug!(error = %e, "The full loading window could not be updated");
            } else {
                warn!(error = %e, "The full loading window could not be updated; repeats log at debug");
            }
        }
    }

    pub fn close(&self) {
        let closed = self.window.upgrade_in_event_loop(|w| {
            if let Err(e) = w.hide() {
                debug!(error = %e, "The full loading window was already hidden");
            }
        });
        if let Err(e) = closed {
            debug!(error = %e, "The full loading window was already gone");
        }
    }
}

fn create(events: UnboundedSender<FullLoadEvent>) -> Result<FullLoadWindow, slint::PlatformError> {
    let window = FullLoadWindow::new()?;
    window
        .global::<super::views::Theme>()
        .set_reduced_motion(crate::preferences::load_reduce_motion());
    fill_labels(&window, crate::i18n::text());
    runtime::repaint_on_expose(&window, |w| w.set_expose_flip(!w.get_expose_flip()));
    wire(&window, &events);
    window.show()?;
    runtime::when_created(&window, |_, hwnd| {
        crate::client_window::take_foreground(hwnd);
    });
    Ok(window)
}

pub(crate) fn fill_labels(window: &FullLoadWindow, text: &Text) {
    window.set_version(crate::version::display_version().into());
    window.set_heading(text.full_loading_title.into());
    window.set_ready_heading(text.full_loading_done_title.into());
    window.set_warning(text.full_loading_warning.into());
    window.set_planning_label(text.full_loading_planning.into());
    window.set_progress_label(text.full_loading_progress_label.into());
    window.set_skip_label(text.full_loading_skip.into());
    window.set_close_label(text.full_loading_close.into());
}

#[must_use]
pub fn progress_line(text: &Text, view: &FullLoadView) -> String {
    let line = fill(
        text.full_loading_progress,
        "percent",
        &view.percent.to_string(),
    );
    let line = fill(&line, "done", &view.done_mib.to_string());
    fill(&line, "total", &view.total_mib.to_string())
}

#[must_use]
pub fn ready_body(text: &Text, view: &FullLoadView) -> String {
    match view.phase {
        FullLoadPhase::Partial => {
            let body = fill(
                text.full_loading_partial_body,
                "done",
                &view.done_mib.to_string(),
            );
            fill(&body, "total", &view.total_mib.to_string())
        }
        _ => text.full_loading_done_body.to_owned(),
    }
}

pub(crate) fn apply(window: &FullLoadWindow, text: &Text, view: &FullLoadView) {
    window.set_state(match view.phase {
        FullLoadPhase::Planning => FullLoadState::Planning,
        FullLoadPhase::Reading => FullLoadState::Reading,
        FullLoadPhase::Done => FullLoadState::Done,
        FullLoadPhase::Partial => FullLoadState::Partial,
    });
    window.set_percent(i32::from(view.percent.min(100)));
    window.set_progress(f32::from(view.percent.min(100)) / 100.0);
    window.set_progress_line(progress_line(text, view).into());
    let eta = view
        .eta_secs
        .map(|secs| fill(text.full_loading_eta, "seconds", &secs.to_string()))
        .unwrap_or_default();
    window.set_eta_line(eta.into());
    window.set_ready_body(ready_body(text, view).into());
}

fn emit(events: &UnboundedSender<FullLoadEvent>, event: FullLoadEvent) {
    if events.send(event).is_err() {
        debug!(
            ?event,
            "Nobody is listening to the full loading window any more"
        );
    }
}

pub(crate) fn wire(window: &FullLoadWindow, events: &UnboundedSender<FullLoadEvent>) {
    let tx = events.clone();
    window.on_skip(move || emit(&tx, FullLoadEvent::Skip));
    let tx = events.clone();
    window.on_dismiss(move || emit(&tx, FullLoadEvent::Close));
    let tx = events.clone();
    let weak = window.as_weak();
    window.window().on_close_requested(move || {
        let finished = weak
            .upgrade()
            .is_some_and(|w| matches!(w.get_state(), FullLoadState::Done | FullLoadState::Partial));
        emit(
            &tx,
            if finished {
                FullLoadEvent::Close
            } else {
                FullLoadEvent::Skip
            },
        );
        slint::CloseRequestResponse::HideWindow
    });
}

#[cfg(test)]
mod tests;
