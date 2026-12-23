use super::*;
use crate::protocol::announcement_from_state as announcement;
use bullet_core::overlay::OverlayTarget;
use bullet_core::phase::GamePhase;
use bullet_core::state::AppState;

fn picking_103() -> AppState {
    AppState {
        phase: GamePhase::ChampSelect,
        champion_id: Some(103),
        local_puuid: Some("me-1".into()),
        party_share: true,
        overlay_target: Some(OverlayTarget {
            champion_id: 103,
            skin_id: 103_015,
            chroma_id: None,
        }),
        ..Default::default()
    }
}

#[test]
fn test_a_pick_is_announced_only_while_its_match_is_live() {
    let mut state = picking_103();
    for phase in [
        GamePhase::ChampSelect,
        GamePhase::Finalization,
        GamePhase::GameStart,
        GamePhase::InProgress,
        GamePhase::Reconnect,
    ] {
        state.phase = phase;
        assert!(
            announcement(&state, 7).is_some(),
            "{phase:?} belongs to the match the pick was made in"
        );
    }

    for phase in [
        GamePhase::None,
        GamePhase::Lobby,
        GamePhase::Matchmaking,
        GamePhase::ReadyCheck,
        GamePhase::CheckedIntoTournament,
        GamePhase::WaitingForStats,
        GamePhase::PreEndOfGame,
        GamePhase::EndOfGame,
        GamePhase::FailedToLaunch,
        GamePhase::TerminatedInError,
    ] {
        state.phase = phase;
        assert_eq!(
            announcement(&state, 7),
            None,
            "{phase:?}: a champion here can only be a stale one"
        );
    }
}

#[test]
fn test_we_announce_only_a_valid_pick_for_our_own_champion() {
    let mut state = AppState {
        phase: GamePhase::ChampSelect,
        champion_id: Some(103),
        local_puuid: Some("me-1".into()),
        party_share: true,
        overlay_target: Some(OverlayTarget {
            champion_id: 103,
            skin_id: 103_015,
            chroma_id: None,
        }),
        ..Default::default()
    };
    let a = announcement(&state, 7).expect("announces");
    assert_eq!((a.member_id, a.champion_id, a.skin_id), (7, 103, 103_015));

    state.champion_id = Some(1);
    assert_eq!(
        announcement(&state, 7),
        None,
        "a stale pick for another champion is not sent"
    );

    state.champion_id = Some(60_103);
    state.overlay_target = Some(OverlayTarget {
        champion_id: 60_103,
        skin_id: 103_015,
        chroma_id: None,
    });
    assert_eq!(
        announcement(&state, 7),
        None,
        "Rift Classic is not part of party"
    );

    state.champion_id = Some(103);
    state.overlay_target = Some(OverlayTarget {
        champion_id: 103,
        skin_id: 103_015,
        chroma_id: None,
    });
    state.local_puuid = None;
    assert_eq!(
        announcement(&state, 7),
        None,
        "without our PUUID nobody could verify us"
    );
}

#[test]
fn test_nothing_is_announced_before_the_player_agrees_to_share() {
    let state = AppState {
        party_share: false,
        ..picking_103()
    };
    assert_eq!(announcement(&state, 7), None);
}

#[test]
fn test_a_stable_session_restarts_the_reconnect_backoff() {
    assert_eq!(retry_backoff(BACKOFF_MAX, STABLE_SESSION), BACKOFF_MIN);
    assert_eq!(
        retry_backoff(BACKOFF_MAX, Duration::from_secs(3 * 3600)),
        BACKOFF_MIN
    );
    assert_eq!(
        retry_backoff(Duration::from_secs(8), Duration::from_secs(2)),
        Duration::from_secs(8)
    );
}

struct StalledRelay;

impl futures_util::Sink<Message> for StalledRelay {
    type Error = std::convert::Infallible;

    fn poll_ready(
        self: std::pin::Pin<&mut Self>,
        _: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Result<(), Self::Error>> {
        std::task::Poll::Pending
    }

    fn start_send(self: std::pin::Pin<&mut Self>, _: Message) -> Result<(), Self::Error> {
        Ok(())
    }

    fn poll_flush(
        self: std::pin::Pin<&mut Self>,
        _: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Result<(), Self::Error>> {
        std::task::Poll::Pending
    }

    fn poll_close(
        self: std::pin::Pin<&mut Self>,
        _: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Result<(), Self::Error>> {
        std::task::Poll::Pending
    }
}

#[tokio::test]
async fn a_relay_that_stops_taking_messages_ends_the_session_instead_of_hanging_it() {
    let sent = deliver(
        &mut StalledRelay,
        Message::Text("ping".into()),
        Duration::from_millis(50),
    )
    .await;
    assert!(matches!(sent, Err(PartyError::Relay(_))));
}

#[tokio::test]
async fn a_relay_that_takes_the_message_is_a_delivery() {
    let sent = deliver(
        &mut futures_util::sink::drain(),
        Message::Text("ping".into()),
        Duration::from_millis(50),
    )
    .await;
    assert!(sent.is_ok());
}

#[tokio::test]
async fn a_relay_that_rejects_the_message_reports_why() {
    let mut closed = Box::pin(futures_util::sink::unfold((), |(), _: Message| async {
        Err::<(), _>("closed")
    }));
    let sent = deliver(
        &mut closed,
        Message::Text("ping".into()),
        Duration::from_millis(50),
    )
    .await;
    assert!(matches!(sent, Err(PartyError::Relay(reason)) if reason == "closed"));
}

#[test]
fn member_tracker_rejects_replayed_lower_sequence_and_accepts_same_or_newer() {
    let mut tracker = MemberTracker::default();
    assert!(tracker.accept_seq(9, 1).is_ok());
    assert!(tracker.accept_seq(9, 1).is_ok());
    assert!(tracker.accept_seq(9, 2).is_ok());
    assert!(tracker.accept_seq(9, 1).is_err());
    assert!(tracker.accept_seq(9, 0).is_err());
    assert!(tracker.accept_seq(10, 0).is_ok());
}

#[test]
fn a_long_outage_warns_once_then_reports_every_tenth_attempt() {
    let levels: Vec<Loudness> = (1..=21).map(link::loudness).collect();
    assert_eq!(levels[0], Loudness::Warn);
    assert_eq!(levels[9], Loudness::Info);
    assert_eq!(levels[19], Loudness::Info);
    let quiet = levels.iter().filter(|l| **l == Loudness::Quiet).count();
    assert_eq!(quiet, 18);
}

#[test]
fn relay_host_keeps_only_the_authority_and_never_the_room_key() {
    assert_eq!(
        relay_host("wss://relay.example.workers.dev/room?key=0123456789abcdef0123456789abcdef"),
        "relay.example.workers.dev"
    );
    assert_eq!(relay_host("ws://127.0.0.1:8787"), "127.0.0.1:8787");
}

#[test]
fn link_counts_failed_attempts_and_resets_them_on_connect() {
    let mut link = Link::default();
    assert_eq!(link.begin_attempt(), 1);
    assert_eq!(link.ended(), (None, Loudness::Warn));
    assert_eq!(link.begin_attempt(), 2);
    assert_eq!(link.ended(), (None, Loudness::Quiet));
    assert_eq!(link.begin_attempt(), 3);
    assert!(link.connected().is_some());
    let (lasted, loudness) = link.ended();
    assert!(lasted.is_some());
    assert_eq!(loudness, Loudness::Warn);
    assert_eq!((link.connects, link.down_attempts), (1, 0));
}

#[test]
fn a_reconnect_keeps_the_announcement_sequence_ahead_of_what_the_room_has_seen() {
    let mut link = Link::default();
    let mut room = MemberTracker::default();
    link.begin_attempt();
    link.connected();
    for _ in 0..3 {
        assert!(room.accept_seq(7, link.next_seq()).is_ok());
    }
    link.ended();
    link.begin_attempt();
    link.connected();
    assert_eq!(
        room.accept_seq(7, link.next_seq()),
        Ok(()),
        "the pick announced after a reconnect is not a replay"
    );
}
