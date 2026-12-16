use super::sync::unread_summoner_is_degradation;
use super::*;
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
