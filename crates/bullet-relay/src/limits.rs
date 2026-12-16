use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tracing::{debug, warn};

use crate::{MAX_MEMBERS, MAX_MESSAGE_BYTES};

pub struct IpLimiter {
    max_per_ip: usize,
    counts: Mutex<HashMap<IpAddr, usize>>,
}

pub struct IpPermit {
    limiter: Arc<IpLimiter>,
    ip: IpAddr,
}

impl IpLimiter {
    #[must_use]
    pub fn new(max_per_ip: usize) -> Self {
        Self {
            max_per_ip: max_per_ip.max(1),
            counts: Mutex::new(HashMap::new()),
        }
    }

    #[must_use]
    pub fn max_per_ip(&self) -> usize {
        self.max_per_ip
    }

    #[must_use]
    pub fn try_acquire(self: &Arc<Self>, ip: IpAddr) -> Option<IpPermit> {
        let mut counts = self
            .counts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let entry = counts.entry(ip).or_insert(0);
        if *entry >= self.max_per_ip {
            return None;
        }
        *entry += 1;
        Some(IpPermit {
            limiter: Arc::clone(self),
            ip,
        })
    }

    fn release(&self, ip: IpAddr) {
        let mut counts = self
            .counts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(count) = counts.get_mut(&ip) {
            if *count <= 1 {
                counts.remove(&ip);
            } else {
                *count -= 1;
            }
        }
    }
}

impl Drop for IpPermit {
    fn drop(&mut self) {
        self.limiter.release(self.ip);
    }
}

pub const WARN_EVERY_SECS: u64 = 60;

pub struct Throttle {
    last_secs: AtomicU64,
    pending: AtomicU64,
}

impl Throttle {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            last_secs: AtomicU64::new(0),
            pending: AtomicU64::new(0),
        }
    }

    #[must_use]
    pub fn admit(&self, count: u64) -> Option<u64> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        self.admit_at(now, count)
    }

    #[must_use]
    pub fn admit_at(&self, now_secs: u64, count: u64) -> Option<u64> {
        let last = self.last_secs.load(Ordering::Relaxed);
        if now_secs.saturating_sub(last) >= WARN_EVERY_SECS
            && self
                .last_secs
                .compare_exchange(last, now_secs, Ordering::Relaxed, Ordering::Relaxed)
                .is_ok()
        {
            Some(self.pending.swap(0, Ordering::Relaxed) + count)
        } else {
            self.pending.fetch_add(count, Ordering::Relaxed);
            None
        }
    }
}

pub static ROOM_FULL: Throttle = Throttle::new();
pub static PER_IP: Throttle = Throttle::new();
pub static HANDSHAKE: Throttle = Throttle::new();
pub static INVALID_KEY: Throttle = Throttle::new();
pub static JOIN_TIMEOUTS: Throttle = Throttle::new();
pub static BAD_MESSAGE: Throttle = Throttle::new();
pub static SNAPSHOT_SKIPS: Throttle = Throttle::new();

pub fn room_prefix(key: &str) -> &str {
    key.get(..8).unwrap_or(key)
}

pub fn elapsed_ms(since: tokio::time::Instant) -> u64 {
    u64::try_from(since.elapsed().as_millis()).unwrap_or(u64::MAX)
}

pub async fn respond_and_close(stream: &mut TcpStream, response: &[u8]) {
    let mut discard = [0u8; 1024];
    let _ = stream.read(&mut discard).await; // ignore-ok: consume request before response
    let _ = stream.write_all(response).await; // ignore-ok: client disconnect
    let _ = stream.flush().await; // ignore-ok: client disconnect
    let _ = stream.shutdown().await; // ignore-ok: clean TCP FIN
}

pub fn note_room_full(stage: &'static str) {
    match ROOM_FULL.admit(1) {
        Some(count) => warn!(
            max_members = MAX_MEMBERS,
            stage, count, "Join refused: the room is full"
        ),
        None => debug!(stage, "Join refused: the room is full"),
    }
}

pub fn note_handshake_failure(stage: &'static str, error: &str) {
    match HANDSHAKE.admit(1) {
        Some(count) => warn!(
            stage,
            error,
            count,
            window_secs = WARN_EVERY_SECS,
            "Connection dropped before the WebSocket handshake finished"
        ),
        None => debug!(
            stage,
            error, "Connection dropped before the WebSocket handshake finished"
        ),
    }
}

pub fn note_bad_message(room_prefix: &str, kind: &'static str) {
    if let Some(count) = BAD_MESSAGE.admit(1) {
        warn!(
            room_prefix,
            kind,
            count,
            max_bytes = MAX_MESSAGE_BYTES,
            window_secs = WARN_EVERY_SECS,
            "Client message refused"
        );
    }
}
