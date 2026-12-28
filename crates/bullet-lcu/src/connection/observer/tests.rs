use super::sync::unread_summoner_is_degradation;
use super::*;
use bullet_core::phase::GamePhase;
use bullet_core::state::new_state_channel;
use std::time::Duration;

#[tokio::test]
async fn test_observer_cancellation_during_discovery() {
    let (tx, _rx) = new_state_channel();
    let observer = LcuObserver::new(tx, Some(PathBuf::from("non_existent_lockfile_123.tmp")));

    let token = CancellationToken::new();
    let child_token = token.clone();

    let handle = tokio::spawn(async move {
        observer.run(child_token).await;
    });

    tokio::time::sleep(Duration::from_millis(50)).await;
    token.cancel();

    let res = tokio::time::timeout(Duration::from_secs(2), handle).await;
    assert!(
        res.is_ok(),
        "observer should terminate cleanly on cancellation"
    );
}

#[test]
fn test_only_the_first_failure_of_a_connect_streak_is_loud() {
    let mut streak = ConnectStreak::default();
    assert!(streak.failed(), "the first failure warns");
    assert!(!streak.failed(), "a retry while the client starts is quiet");
    assert!(!streak.failed());
    assert_eq!(streak.failures, 3);
    streak.connected();
    assert!(
        streak.failed(),
        "a new streak after a connection warns again"
    );
}

#[test]
fn test_an_unread_summoner_warns_only_when_no_player_is_known() {
    assert!(unread_summoner_is_degradation(false));
    assert!(!unread_summoner_is_degradation(true));
}

#[tokio::test]
async fn a_player_the_client_did_not_know_yet_is_learned_on_the_next_event() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let server = tokio::spawn(async move {
        let answers = [
            ("404 Not Found", "{}"),
            ("200 OK", r#"{"puuid":"me","gameName":"Player"}"#),
        ];
        for (status, body) in answers {
            let (mut socket, _) = listener.accept().await.expect("accept");
            let mut request = [0u8; 4096];
            let read = socket.read(&mut request).await.expect("read");
            assert!(request[..read].starts_with(b"GET /lol-summoner/v1/current-summoner"));
            let answer = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            socket.write_all(answer.as_bytes()).await.expect("write");
        }
    });
    let lockfile = Lockfile::parse(&format!("LeagueClient:1:{port}:secret:https")).expect("line");
    let client = crate::client::LcuClient::new(&lockfile, Duration::from_secs(5))
        .expect("client")
        .over_plain_http();
    let (tx, _rx) = new_state_channel();
    let observer = LcuObserver::new(tx.clone(), None);
    let (mut held, mut failures) = (held::HeldMatch::default(), 0);

    observer
        .after_event(&client, &mut held, &mut failures)
        .await;
    assert_eq!(tx.borrow().local_puuid, None);
    observer
        .after_event(&client, &mut held, &mut failures)
        .await;
    assert_eq!(tx.borrow().local_puuid.as_deref(), Some("me"));
    observer
        .after_event(&client, &mut held, &mut failures)
        .await;
    server.await.expect("a known player is not asked for again");
}

fn champ_select_with_a_skin() -> bullet_core::state::StateSender {
    let (tx, _) = new_state_channel();
    bullet_core::state::set_phase(&tx, GamePhase::ChampSelect);
    bullet_core::state::set_champion(&tx, 103);
    bullet_core::state::set_overlay_target(
        &tx,
        bullet_core::overlay::OverlayTarget {
            champion_id: 103,
            skin_id: 103_015,
            chroma_id: None,
        },
    );
    tx
}

fn keeps_the_skin(tx: &bullet_core::state::StateSender) -> bool {
    tx.borrow().overlay_target.is_some()
}

#[tokio::test]
async fn test_a_lost_client_keeps_the_chosen_skin_and_the_match() {
    let dir = std::env::temp_dir().join(format!("bullet-held-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let server = tokio::spawn(async move { while listener.accept().await.is_ok() {} });
    let lockfile = dir.join("lockfile");
    let line = format!("LeagueClient:{}:{port}:secret:https", std::process::id());
    std::fs::write(&lockfile, line).expect("lockfile");

    let tx = champ_select_with_a_skin();
    let observer = LcuObserver::new(tx.clone(), Some(lockfile));
    let token = CancellationToken::new();
    let stop = token.clone();
    let running = tokio::spawn(async move { observer.run(stop).await });
    tokio::time::sleep(Duration::from_millis(1500)).await;
    token.cancel();
    let stopped = tokio::time::timeout(Duration::from_secs(5), running).await;
    assert!(stopped.is_ok(), "the observer stops when it is cancelled");
    server.abort();
    std::fs::remove_dir_all(&dir).expect("cleanup");

    assert_eq!(tx.borrow().phase, GamePhase::ChampSelect);
    assert!(keeps_the_skin(&tx));
}

#[test]
fn test_reconnecting_keeps_the_same_match_and_clears_another_one() {
    let cases = [
        (Some(GamePhase::ChampSelect), Some(7), true),
        (Some(GamePhase::InProgress), Some(7), true),
        (Some(GamePhase::ChampSelect), None, true),
        (None, None, true),
        (Some(GamePhase::ChampSelect), Some(8), false),
        (Some(GamePhase::InProgress), Some(8), false),
        (None, Some(8), false),
        (Some(GamePhase::None), None, false),
    ];
    for (phase, match_id, kept) in cases {
        let tx = champ_select_with_a_skin();
        let mut held = held::HeldMatch::default();
        assert!(held.needs_match_id(GamePhase::ChampSelect));
        held.learned(Some(7));
        held.disconnected(&tx, Instant::now());
        held.reconnected(&tx, phase, match_id);
        assert_eq!(keeps_the_skin(&tx), kept, "{phase:?} {match_id:?}");
    }
}

#[test]
fn test_a_new_match_is_looked_up_again_after_the_lobby() {
    let mut held = held::HeldMatch::default();
    assert!(held.needs_match_id(GamePhase::ChampSelect));
    held.learned(Some(7));
    assert!(!held.needs_match_id(GamePhase::InProgress));
    assert!(!held.needs_match_id(GamePhase::Lobby));
    assert!(held.needs_match_id(GamePhase::ChampSelect));
    assert!(!held.needs_match_id(GamePhase::ChampSelect));
}

#[test]
fn test_a_client_that_never_returns_is_cleared_only_without_a_game() {
    let tx = champ_select_with_a_skin();
    let mut held = held::HeldMatch::default();
    let start = Instant::now();
    held.expire(&tx, start + held::ABANDONED_AFTER, false, || false);
    assert!(keeps_the_skin(&tx), "a connected client never expires");

    held.disconnected(&tx, start);
    let long = start + held::ABANDONED_AFTER * 10;
    held.expire(&tx, long, false, || true);
    assert!(keeps_the_skin(&tx), "a running game keeps the match");
    held.disconnected(&tx, long + Duration::from_secs(60));
    held.expire(&tx, long + Duration::from_secs(60), false, || false);
    assert!(keeps_the_skin(&tx), "the client may still be restarting");

    held.expire(&tx, long + held::ABANDONED_AFTER, false, || false);
    assert_eq!(tx.borrow().phase, GamePhase::None);
    assert!(!keeps_the_skin(&tx));
}

#[test]
fn test_a_client_closed_in_champ_select_gives_the_game_files_back_at_once() {
    for (phase, closed, kept) in [
        (GamePhase::ChampSelect, true, false),
        (GamePhase::ChampSelect, false, true),
        (GamePhase::InProgress, true, true),
    ] {
        let tx = champ_select_with_a_skin();
        bullet_core::state::set_phase(&tx, phase);
        let mut held = held::HeldMatch::default();
        let now = Instant::now();
        held.disconnected(&tx, now);
        held.expire(&tx, now, closed, || false);
        assert_eq!(keeps_the_skin(&tx), kept, "{phase:?} closed={closed}");
    }
}

#[tokio::test]
async fn test_a_game_that_starts_without_the_client_is_followed() {
    for (connected, running, phase) in [
        (false, (|| true) as fn() -> bool, GamePhase::InProgress),
        (false, || false, GamePhase::ChampSelect),
        (true, || true, GamePhase::ChampSelect),
    ] {
        let tx = champ_select_with_a_skin();
        bullet_core::state::set_lcu_connected(&tx, connected);
        let watch = held::follow(&tx, Duration::from_millis(5), running);
        let ended = tokio::time::timeout(Duration::from_millis(400), watch).await;
        assert!(ended.is_err(), "it only ends with the observer");
        assert_eq!(tx.borrow().phase, phase, "connected={connected}");
        assert!(keeps_the_skin(&tx));
    }
}
