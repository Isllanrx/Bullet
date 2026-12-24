use std::time::Duration;

use futures_util::SinkExt;
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::Error as WsError;
use tokio_tungstenite::tungstenite::Message;

pub(super) use crate::config::relay_host;
use crate::error::PartyError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Loudness {
    Warn,
    Info,
    Quiet,
}

#[must_use]
pub(super) fn loudness(attempt: u32) -> Loudness {
    if attempt <= 1 {
        Loudness::Warn
    } else if attempt % 10 == 0 {
        Loudness::Info
    } else {
        Loudness::Quiet
    }
}

macro_rules! outage {
    ($loudness:expr, $($rest:tt)+) => {
        match $loudness {
            Loudness::Warn => tracing::warn!($($rest)+),
            Loudness::Info => tracing::info!($($rest)+),
            Loudness::Quiet => tracing::debug!($($rest)+),
        }
    };
}
pub(super) use outage;

#[must_use]
pub(super) fn ms(elapsed: Duration) -> u64 {
    u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
}

#[must_use]
pub(super) fn connect_error_kind(error: &WsError) -> (&'static str, Option<u16>) {
    match error {
        WsError::Http(response) => ("http_status", Some(response.status().as_u16())),
        WsError::Io(_) => ("io", None),
        WsError::Tls(_) => ("tls", None),
        WsError::Url(_) => ("url", None),
        WsError::Protocol(_) => ("protocol", None),
        _ => ("other", None),
    }
}

#[derive(Default)]
pub(super) struct Link {
    pub(super) connects: u32,
    pub(super) down_attempts: u32,
    pub(super) down_since: Option<Instant>,
    pub(super) connected_at: Option<Instant>,
    pub(super) failure: Option<&'static str>,
    pub(super) status: Option<u16>,
    announced: u64,
}

impl Link {
    pub(super) fn next_seq(&mut self) -> u64 {
        self.announced = self.announced.saturating_add(1);
        self.announced
    }

    pub(super) fn begin_attempt(&mut self) -> u32 {
        self.connected_at = None;
        self.failure = None;
        self.status = None;
        self.down_attempts + 1
    }

    pub(super) fn connected(&mut self) -> Option<u64> {
        let down_ms = self.down_since.take().map(|since| ms(since.elapsed()));
        self.connects += 1;
        self.down_attempts = 0;
        self.connected_at = Some(Instant::now());
        down_ms
    }

    pub(super) fn ended(&mut self) -> (Option<u64>, Loudness) {
        self.down_since.get_or_insert_with(Instant::now);
        match self.connected_at.take() {
            Some(at) => (Some(ms(at.elapsed())), Loudness::Warn),
            None => {
                self.down_attempts += 1;
                (None, loudness(self.down_attempts))
            }
        }
    }
}

pub(super) async fn deliver<S>(
    write: &mut S,
    message: Message,
    within: Duration,
) -> Result<(), PartyError>
where
    S: futures_util::Sink<Message> + Unpin,
    S::Error: std::fmt::Display,
{
    match tokio::time::timeout(within, write.send(message)).await {
        Ok(sent) => sent.map_err(|e| PartyError::Relay(e.to_string())),
        Err(_) => Err(PartyError::Relay(
            "the relay did not take a message in time".into(),
        )),
    }
}
