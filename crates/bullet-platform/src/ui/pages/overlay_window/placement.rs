use super::*;

#[must_use]
pub fn decide_placement(
    state: ClientWindowState,
    wanted: bool,
    monitor: Option<WindowRect>,
    scale: f32,
) -> Option<WindowRect> {
    if !wanted {
        return None;
    }
    match state {
        ClientWindowState::Visible(rect) => {
            let (width, height, padding) = physical_metrics(overlay_size(), scale);
            Some(overlay_placement_on(rect, monitor, width, height, padding))
        }
        ClientWindowState::Hidden | ClientWindowState::Absent => None,
    }
}

fn physical_metrics((width, height): (i32, i32), scale: f32) -> (i32, i32, i32) {
    let physical = |logical: i32| (logical as f32 * scale).round() as i32;
    (physical(width), physical(height), physical(OVERLAY_PADDING))
}

pub(super) fn stays_dismissed(on_screen: bool, dismissed: &AtomicBool) -> bool {
    if !on_screen {
        dismissed.store(false, Ordering::Relaxed);
    }
    dismissed.load(Ordering::Relaxed)
}

#[derive(Debug, Default)]
pub struct OverlayTracker {
    last_client_rect: Option<WindowRect>,
    was_wanted: bool,
}

impl OverlayTracker {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn tick(&mut self, controller: &OverlayController, wanted: bool) -> Option<WindowRect> {
        let client = client_window_state();
        let on_screen = wanted && matches!(client, ClientWindowState::Visible(_));
        if stays_dismissed(on_screen, &DISMISSED) {
            self.was_wanted = false;
            self.last_client_rect = None;
            return None;
        }

        if !wanted {
            if self.was_wanted {
                tracing::info!(reason = "not_wanted", "Overlay hidden");
                controller.hide();
                self.was_wanted = false;
                self.last_client_rect = None;
            }
            return None;
        }

        match client {
            ClientWindowState::Visible(client_rect) => {
                let (width, height, padding) = physical_metrics(overlay_size(), client_scale());
                let rect = overlay_placement(client_rect, width, height, padding);

                if self.last_client_rect != Some(client_rect)
                    || REPOSITION_FAILED.load(Ordering::Relaxed)
                {
                    if !self.was_wanted {
                        tracing::info!(?rect, "Overlay shown");
                    } else if self.last_client_rect != Some(client_rect) {
                        tracing::debug!(?rect, "Overlay repositioned");
                    }
                    controller.show_at(rect);
                    self.last_client_rect = Some(client_rect);
                }
                self.was_wanted = true;
                Some(rect)
            }
            ClientWindowState::Hidden | ClientWindowState::Absent => {
                if self.was_wanted {
                    tracing::info!(reason = "client_window_gone", "Overlay hidden");
                    controller.hide();
                    self.was_wanted = false;
                    self.last_client_rect = None;
                }
                None
            }
        }
    }
}

static GLOBAL_TRACKER: Mutex<Option<OverlayTracker>> = Mutex::new(None);

pub fn track_once(controller: &OverlayController, wanted: bool) -> Option<WindowRect> {
    let mut lock = GLOBAL_TRACKER.lock().unwrap_or_else(|e| e.into_inner());
    let tracker = lock.get_or_insert_with(OverlayTracker::new);
    tracker.tick(controller, wanted)
}
