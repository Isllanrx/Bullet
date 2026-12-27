#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc::error::TrySendError;
use tokio::sync::mpsc::{Sender, channel};
use tokio::sync::{RwLock, Semaphore};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, warn};

pub const MAX_MEMBERS: usize = 10;

pub const MAX_MESSAGE_BYTES: usize = 8192;

pub const MAX_CONNECTIONS: usize = 1024;

pub const MAX_CONNECTIONS_PER_IP: usize = 16;

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

pub const JOIN_TIMEOUT: Duration = Duration::from_secs(15);

const MEMBER_QUEUE: usize = 8;

pub const CLOSE_REPLACED: u16 = 4000;

pub const CLOSE_JOIN_TIMEOUT: u16 = 4008;

pub const CLOSE_ROOM_FULL: u16 = 4009;

mod limits;
mod room;

use limits::{
    INVALID_KEY, IpLimiter, JOIN_TIMEOUTS, PER_IP, WARN_EVERY_SECS, elapsed_ms, note_bad_message,
    note_handshake_failure, note_room_full, respond_and_close, room_prefix,
};
use room::extract_room_key;
pub use room::{ClientInbound, MemberInfo, Room, RoomsMap, SealedBlob, is_valid_room_key};

const HEALTH_RESPONSE: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{\"status\":\"ok\",\"service\":\"bullet-party-relay\"}";

const BAD_REQUEST_RESPONSE: &[u8] =
    b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\nInvalid room key";

const ROOM_FULL_RESPONSE: &[u8] = b"HTTP/1.1 409 Conflict\r\nConnection: close\r\n\r\nRoom is full";

const UPGRADE_REQUIRED_RESPONSE: &[u8] = b"HTTP/1.1 426 Upgrade Required\r\nConnection: close\r\n\r\nBullet party relay: WebSocket upgrade required at /room?key=";

pub struct RelayServer {
    rooms: RoomsMap,
    ip_limiter: Arc<IpLimiter>,
    join_timeout: Duration,
}

impl Default for RelayServer {
    fn default() -> Self {
        Self::new()
    }
}

impl RelayServer {
    #[must_use]
    pub fn new() -> Self {
        Self::with_limits(MAX_CONNECTIONS_PER_IP, JOIN_TIMEOUT)
    }

    #[must_use]
    pub fn with_limits(max_per_ip: usize, join_timeout: Duration) -> Self {
        Self {
            rooms: Arc::new(RwLock::new(HashMap::new())),
            ip_limiter: Arc::new(IpLimiter::new(max_per_ip)),
            join_timeout,
        }
    }

    pub async fn run(self: Arc<Self>, listener: TcpListener, cancel: CancellationToken) {
        let slots = Arc::new(Semaphore::new(MAX_CONNECTIONS));
        let mut accept_failing = false;
        let mut saturated = false;
        loop {
            tokio::select! {
                () = cancel.cancelled() => break,
                res = listener.accept() => {
                    let (stream, peer_addr) = match res {
                        Ok((stream, peer_addr)) => {
                            accept_failing = false;
                            (stream, peer_addr)
                        }
                        Err(e) => {
                            if !accept_failing {
                                warn!(error = %e, "Accept error; retrying until it clears");
                                accept_failing = true;
                            }
                            tokio::time::sleep(Duration::from_millis(50)).await;
                            continue;
                        }
                    };
                    let Ok(slot) = slots.clone().try_acquire_owned() else {
                        if !saturated {
                            warn!(limit = MAX_CONNECTIONS, "Connection refused: the relay is at its connection limit");
                            saturated = true;
                        }
                        continue;
                    };
                    let Some(ip_permit) = self.ip_limiter.try_acquire(peer_addr.ip()) else {
                        if let Some(count) = PER_IP.admit(1) {
                            warn!(limit = self.ip_limiter.max_per_ip(), count, window_secs = WARN_EVERY_SECS, "Connections refused: per-IP limit reached");
                        }
                        continue;
                    };
                    saturated = false;
                    let server = self.clone();
                    tokio::spawn(async move {
                        let _slot = slot;
                        let _ip_permit = ip_permit;
                        server.handle_connection(stream).await;
                    });
                }
            }
        }
    }

    async fn handle_connection(&self, mut stream: TcpStream) {
        let mut peek_buf = [0u8; 1024];
        let n = match tokio::time::timeout(HANDSHAKE_TIMEOUT, stream.peek(&mut peek_buf)).await {
            Ok(Ok(n)) if n > 0 => n,
            Ok(Ok(_)) => return,
            Ok(Err(e)) => {
                note_handshake_failure("request_read", &e.to_string());
                return;
            }
            Err(_) => {
                note_handshake_failure("request_timeout", "");
                return;
            }
        };

        let request_str = String::from_utf8_lossy(&peek_buf[..n]);

        if request_str.starts_with("GET / HTTP/") || request_str.starts_with("GET / ") {
            respond_and_close(&mut stream, HEALTH_RESPONSE).await;
            return;
        }

        let is_websocket = request_str
            .to_ascii_lowercase()
            .contains("upgrade: websocket");
        if !is_websocket {
            debug!("Request refused: WebSocket upgrade required");
            respond_and_close(&mut stream, UPGRADE_REQUIRED_RESPONSE).await;
            return;
        }

        let room_key = extract_room_key(&request_str);
        let Some(key) = room_key else {
            if let Some(count) = INVALID_KEY.admit(1) {
                warn!(
                    count,
                    window_secs = WARN_EVERY_SECS,
                    "Requests refused: invalid room key"
                );
            }
            respond_and_close(&mut stream, BAD_REQUEST_RESPONSE).await;
            return;
        };

        let existing = self.rooms.read().await.get(&key).cloned();
        if let Some(room) = existing {
            if room.read().await.is_full() {
                note_room_full("before the handshake");
                respond_and_close(&mut stream, ROOM_FULL_RESPONSE).await;
                return;
            }
        }

        let config = WebSocketConfig::default()
            .max_message_size(Some(MAX_MESSAGE_BYTES))
            .max_frame_size(Some(MAX_MESSAGE_BYTES));
        let handshake = tokio_tungstenite::accept_async_with_config(stream, Some(config));
        let ws_stream = match tokio::time::timeout(HANDSHAKE_TIMEOUT, handshake).await {
            Ok(Ok(ws)) => ws,
            Ok(Err(e)) => {
                note_handshake_failure("websocket", &e.to_string());
                return;
            }
            Err(_) => {
                note_handshake_failure("websocket_timeout", "");
                return;
            }
        };

        self.run_client_session(ws_stream, key).await;
    }

    async fn join_room(
        &self,
        key: &str,
        sender: Sender<String>,
    ) -> Option<(Arc<RwLock<Room>>, usize)> {
        let mut rooms = self.rooms.write().await;
        let opened = !rooms.contains_key(key);
        let room = rooms
            .entry(key.to_owned())
            .or_insert_with(|| Arc::new(RwLock::new(Room::new())))
            .clone();
        let session_id = {
            let mut joining = room.write().await;
            if joining.is_full() {
                return None;
            }
            joining.add_member(sender)
        };
        if opened {
            info!(
                room_prefix = room_prefix(key),
                rooms = rooms.len(),
                "Relay: room opened"
            );
        }
        Some((room, session_id))
    }

    async fn run_client_session(
        &self,
        ws: tokio_tungstenite::WebSocketStream<TcpStream>,
        room_key: String,
    ) {
        let (mut write, mut read) = ws.split();
        let (tx, mut rx) = channel::<String>(MEMBER_QUEUE);

        let Some((room_arc, session_id)) = self.join_room(&room_key, tx).await else {
            note_room_full("during the handshake");
            let frame = CloseFrame {
                code: CloseCode::Library(CLOSE_ROOM_FULL),
                reason: "room is full".into(),
            };
            let _ = write.send(Message::Close(Some(frame))).await; // ignore-ok: the client is told best effort and retries on its own otherwise
            return;
        };

        let prefix = room_prefix(&room_key);
        let connected_at = tokio::time::Instant::now();
        let mut joined = false;
        let join_deadline = tokio::time::sleep(self.join_timeout);
        tokio::pin!(join_deadline);

        loop {
            tokio::select! {
                () = &mut join_deadline, if !joined => {
                    if let Some(count) = JOIN_TIMEOUTS.admit(1) {
                        warn!(room_prefix = prefix, close_code = CLOSE_JOIN_TIMEOUT, waited_ms = elapsed_ms(connected_at), count, "Session closed: no join sent within the timeout");
                    }
                    let frame = CloseFrame {
                        code: CloseCode::Library(CLOSE_JOIN_TIMEOUT),
                        reason: "join timeout".into(),
                    };
                    let _ = write.send(Message::Close(Some(frame))).await; // ignore-ok: best effort close on join timeout
                    break;
                }
                outgoing = rx.recv() => {
                    let Some(payload) = outgoing else {
                        let frame = CloseFrame {
                            code: CloseCode::Library(CLOSE_REPLACED),
                            reason: "replaced by a newer connection".into(),
                        };
                        let _ = write.send(Message::Close(Some(frame))).await; // ignore-ok: the member was already dropped from the room
                        info!(room_prefix = prefix, close_code = CLOSE_REPLACED, "Relay: session replaced by a newer connection of the same member");
                        break;
                    };
                    if let Err(e) = write.send(Message::Text(payload.into())).await {
                        debug!(room_prefix = prefix, error = %e, "Session ended: could not forward the room snapshot");
                        break;
                    }
                }
                incoming = read.next() => {
                    let Some(msg_res) = incoming else { break };
                    let msg = match msg_res {
                        Ok(m) => m,
                        Err(e) => {
                            if matches!(e, tokio_tungstenite::tungstenite::Error::Capacity(_)) {
                                note_bad_message(prefix, "oversize");
                            } else {
                                debug!(room_prefix = prefix, error = %e, "Session ended with a read error");
                            }
                            break;
                        }
                    };

                    match msg {
                        Message::Text(text) => {
                            if text == "ping" {
                                let _ = write.send(Message::Text("pong".into())).await; // ignore-ok: pong response
                                continue;
                            }
                            let inbound = match serde_json::from_str::<ClientInbound>(&text) {
                                Ok(inbound) => inbound,
                                Err(e) => {
                                    debug!(room_prefix = prefix, category = ?e.classify(), text_len = text.len(), "Message not understood; ignored");
                                    note_bad_message(prefix, "not_understood");
                                    continue;
                                }
                            };
                            match inbound {
                                ClientInbound::Join { summoner_id, .. } => {
                                    if summoner_id == 0 {
                                        note_bad_message(prefix, "join_id_zero");
                                        continue;
                                    }
                                    let mut room = room_arc.write().await;
                                    let replaced = room.update_join(session_id, summoner_id);
                                    if !std::mem::replace(&mut joined, true) {
                                        info!(room_prefix = prefix, members_after = room.live_members(), replaced, join_ms = elapsed_ms(connected_at), "Relay: member joined");
                                    }
                                }
                                ClientInbound::Skin { skin } => {
                                    if !joined {
                                        note_bad_message(prefix, "skin_before_join");
                                        continue;
                                    }
                                    let mut room = room_arc.write().await;
                                    room.update_skin(session_id, skin);
                                }
                                ClientInbound::Leave => {
                                    let _ = write.close().await; // ignore-ok: close on leave
                                    break;
                                }
                            }
                        }
                        Message::Ping(payload) => {
                            let _ = write.send(Message::Pong(payload)).await; // ignore-ok: pong
                        }
                        Message::Close(_) => break,
                        _ => {}
                    }
                }
            }
        }

        let is_empty = {
            let mut room = room_arc.write().await;
            room.remove_member(session_id);
            if joined {
                info!(
                    room_prefix = prefix,
                    members_after = room.live_members(),
                    lifetime_ms = elapsed_ms(connected_at),
                    "Relay: member left"
                );
            }
            room.is_empty()
        };

        if is_empty {
            let mut rooms = self.rooms.write().await;
            if let Some(r) = rooms.get(&room_key) {
                if r.read().await.is_empty() {
                    rooms.remove(&room_key);
                    info!(
                        room_prefix = prefix,
                        rooms = rooms.len(),
                        "Relay: room closed"
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
