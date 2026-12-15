use super::*;

fn v(tag: &str) -> Version {
    Version::parse(tag).expect("version")
}

#[test]
fn tags_in_every_released_shape_parse() {
    assert_eq!(v("v1.1"), v("1.1.0"));
    assert_eq!(v("V2.0"), v("2.0.0"));
    assert_eq!(v("1.0.0"), v("v1.0"));
    assert_eq!(v("v1.2.3").to_string(), "1.2.3");
    assert_eq!(v("v1.10").to_string(), "1.10");
}

#[test]
fn anything_but_a_plain_version_is_refused() {
    for tag in [
        "", "v", "1", "v1.", "1.1-beta", "1.1.0.4", "latest", "1.x", "+1.2", "1. 2",
    ] {
        assert_eq!(Version::parse(tag), None, "{tag}");
    }
}

#[test]
fn versions_compare_numerically() {
    assert!(v("1.10") > v("1.9"));
    assert!(v("2.0") > v("1.99.99"));
    assert!(v("1.1.1") > v("1.1"));
}

#[test]
fn the_running_version_is_readable() {
    assert!(Version::current().is_some());
}

#[test]
fn only_a_newer_published_release_is_offered() {
    let current = v("1.1");
    let newer = r#"{"tag_name":"v1.2","draft":false,"prerelease":false,"html_url":"x"}"#;
    let offered = |body: &str| newer_release(current, body).map(|o| o.map(|o| o.version));
    assert_eq!(offered(newer), Ok(Some(v("1.2"))));
    let same = r#"{"tag_name":"v1.1"}"#;
    assert_eq!(offered(same), Ok(None));
    let older = r#"{"tag_name":"v1.0.0"}"#;
    assert_eq!(offered(older), Ok(None));
    let pre = r#"{"tag_name":"v9.0","prerelease":true}"#;
    assert_eq!(offered(pre), Ok(None));
    let draft = r#"{"tag_name":"v9.0","draft":true}"#;
    assert_eq!(offered(draft), Ok(None));
}

#[test]
fn malformed_answers_are_errors_not_offers() {
    let current = v("1.1");
    assert!(newer_release(current, "not json").is_err());
    assert!(newer_release(current, r#"{"message":"Not Found"}"#).is_err());
    assert!(newer_release(current, r#"{"tag_name":"nightly"}"#).is_err());
}

#[test]
fn urls_point_at_the_project_repository() {
    let repo = REPOSITORY.trim_end_matches('/');
    let path = repo.trim_start_matches("https://github.com/");
    assert!(repo.starts_with("https://github.com/"));
    assert_eq!(
        latest_release_api(),
        format!("https://api.github.com/repos/{path}/releases/latest")
    );
    assert_eq!(release_page(), format!("{repo}/releases/latest"));
}

#[test]
fn the_check_can_be_turned_off() {
    assert!(is_enabled(None));
    assert!(is_enabled(Some("1")));
    assert!(is_enabled(Some("on")));
    for off in ["0", "off", "OFF", " false ", "no"] {
        assert!(!is_enabled(Some(off)), "{off}");
    }
}

#[test]
fn no_notice_interrupts_a_match() {
    for phase in [
        GamePhase::ReadyCheck,
        GamePhase::ChampSelect,
        GamePhase::Finalization,
        GamePhase::GameStart,
        GamePhase::InProgress,
        GamePhase::Reconnect,
    ] {
        assert!(is_busy(phase), "{phase:?}");
    }
    for phase in [GamePhase::None, GamePhase::Lobby, GamePhase::EndOfGame] {
        assert!(!is_busy(phase), "{phase:?}");
    }
}

#[test]
fn a_version_is_announced_once() {
    let dir = std::env::temp_dir().join(format!("bullet_update_notice_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir); // ignore-ok: fixture may not exist yet
    std::fs::create_dir_all(&dir).expect("fixture dir");
    assert!(!already_notified(&dir, v("1.2")));
    remember_notified(&dir, v("1.2"));
    assert!(already_notified(&dir, v("1.2")));
    assert!(!already_notified(&dir, v("1.3")));
    let _ = std::fs::remove_dir_all(&dir); // ignore-ok: fixture cleanup
}

#[test]
fn the_notice_holds_the_latest_seen_version() {
    let notice = UpdateNotice::default();
    assert_eq!(notice.available(), None);
    notice.set(v("1.2"));
    assert_eq!(notice.clone().available(), Some(v("1.2")));
}
