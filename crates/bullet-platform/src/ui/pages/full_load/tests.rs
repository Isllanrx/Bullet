use super::*;
use crate::i18n::Language;
use i_slint_backend_testing::ElementHandle;

fn window_with(text: &Text, view: &FullLoadView) -> FullLoadWindow {
    let window = FullLoadWindow::new().expect("full loading window");
    fill_labels(&window, text);
    apply(&window, text, view);
    window
}

fn find(window: &FullLoadWindow, label: &str) -> ElementHandle {
    ElementHandle::find_by_accessible_label(window, label)
        .next()
        .unwrap_or_else(|| panic!("control {label}"))
}

#[test]
fn every_dictionary_fills_the_window_without_empty_labels() {
    i_slint_backend_testing::init_no_event_loop();
    for language in Language::ALL {
        let text = language.text();
        let window = window_with(text, &FullLoadView::default());
        for label in [
            window.get_heading(),
            window.get_ready_heading(),
            window.get_warning(),
            window.get_planning_label(),
            window.get_progress_label(),
            window.get_skip_label(),
            window.get_close_label(),
        ] {
            assert!(!label.is_empty(), "{language:?}");
        }
    }
}

#[test]
fn a_running_load_shows_progress_warning_and_skip() {
    i_slint_backend_testing::init_no_event_loop();
    let text = Language::English.text();
    let view = FullLoadView {
        phase: FullLoadPhase::Reading,
        percent: 42,
        done_mib: 840,
        total_mib: 2000,
        eta_secs: Some(31),
    };
    let window = window_with(text, &view);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    wire(&window, &tx);

    let progress = find(&window, text.full_loading_progress_label);
    assert_eq!(
        progress.accessible_role(),
        Some(i_slint_backend_testing::AccessibleRole::ProgressIndicator)
    );
    assert_eq!(progress.accessible_value().as_deref(), Some("42%"));
    find(&window, text.full_loading_warning);
    find(&window, "42% · 840 of 2000 MiB");
    assert_eq!(window.get_eta_line(), "About 31 s left");
    assert!(
        ElementHandle::find_by_accessible_label(&window, text.full_loading_close)
            .next()
            .is_none(),
        "close appears only when loading is over"
    );

    find(&window, text.full_loading_skip).invoke_accessible_default_action();
    assert_eq!(rx.try_recv().ok(), Some(FullLoadEvent::Skip));
}

#[test]
fn a_finished_load_says_league_can_be_opened_and_offers_close() {
    i_slint_backend_testing::init_no_event_loop();
    let text = Language::English.text();
    let window = window_with(
        text,
        &FullLoadView {
            phase: FullLoadPhase::Done,
            percent: 100,
            done_mib: 4200,
            total_mib: 4200,
            eta_secs: None,
        },
    );
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    wire(&window, &tx);

    find(&window, text.full_loading_done_title);
    find(&window, text.full_loading_done_body);
    let progress = find(&window, text.full_loading_progress_label);
    assert_eq!(progress.accessible_value().as_deref(), Some("100%"));
    assert!(
        ElementHandle::find_by_accessible_label(&window, text.full_loading_skip)
            .next()
            .is_none()
    );
    find(&window, text.full_loading_close).invoke_accessible_default_action();
    assert_eq!(rx.try_recv().ok(), Some(FullLoadEvent::Close));
}

#[test]
fn a_partial_load_reports_how_much_entered_memory() {
    i_slint_backend_testing::init_no_event_loop();
    let text = Language::Portuguese.text();
    let view = FullLoadView {
        phase: FullLoadPhase::Partial,
        percent: 61,
        done_mib: 1200,
        total_mib: 1960,
        eta_secs: None,
    };
    let body = ready_body(text, &view);
    assert!(body.contains("1200") && body.contains("1960"), "{body}");
    assert!(!body.contains('{'), "{body}");
    let window = window_with(text, &view);
    assert_eq!(window.get_ready_body(), body.as_str());
}

#[test]
fn every_dictionary_fills_the_progress_template() {
    let view = FullLoadView {
        phase: FullLoadPhase::Reading,
        percent: 7,
        done_mib: 12,
        total_mib: 345,
        eta_secs: Some(9),
    };
    for language in Language::ALL {
        let line = progress_line(language.text(), &view);
        assert!(
            line.contains('7')
                && line.contains("12")
                && line.contains("345")
                && !line.contains('{'),
            "{language:?}: {line}"
        );
    }
}
