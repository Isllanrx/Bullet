use std::collections::HashMap;

use bullet_core::party::PartyStatus;
use bullet_core::state::{StateReceiver, StateSender, set_party_peers, set_party_status};
use tracing::{info, warn};

use crate::crypto::RoomCipher;
use crate::protocol::{Announcement, RelayMessage, open_member_with_seq};

#[derive(Default)]
pub(super) struct MemberTracker {
    rejections: HashMap<u64, String>,
    last_seq: HashMap<u64, u64>,
}

impl MemberTracker {
    pub(super) fn apply_relay_text(
        &mut self,
        text: &str,
        cipher: &RoomCipher,
        own_member: u64,
        state_rx: &StateReceiver,
        state_tx: &StateSender,
    ) -> Result<(), serde_json::Error> {
        let RelayMessage::Members { members } = serde_json::from_str(text)?;

        let mut peers = Vec::new();
        if state_rx.borrow().party_share {
            let present: Vec<u64> = members
                .iter()
                .filter_map(|m| m.summoner_id.as_u64())
                .collect();
            self.rejections
                .retain(|id, _| present.contains(id) || *id > u64::MAX - members.len() as u64);
            self.last_seq.retain(|id, _| present.contains(id));

            for (index, member) in members.iter().enumerate() {
                let member_id = member
                    .summoner_id
                    .as_u64()
                    .unwrap_or(u64::MAX - index as u64);
                match open_member_with_seq(member, cipher, own_member) {
                    Ok(Some((peer, seq))) => {
                        if let Err(reason) = self.accept_seq(member_id, seq) {
                            self.record_rejection(member_id, reason.to_owned());
                            continue;
                        }
                        self.rejections.remove(&member_id);
                        peers.push(peer);
                    }
                    Ok(None) => {
                        self.rejections.remove(&member_id);
                    }
                    Err(e) => {
                        self.record_rejection(member_id, e.to_string());
                    }
                }
            }
        }
        peers.sort_by_key(|p| p.member_id);

        if state_rx.borrow().party_peers != peers {
            info!(
                members = members.len(),
                announcing = peers.len(),
                picks = ?peers.iter().map(|p| (p.champion_id, p.entry_id())).collect::<Vec<_>>(),
                "Party: room picks changed"
            );
        }
        set_party_status(
            state_tx,
            PartyStatus::Connected {
                members: members.len(),
            },
        );
        set_party_peers(state_tx, peers);
        Ok(())
    }

    pub(super) fn accept_seq(&mut self, member_id: u64, seq: u64) -> Result<(), &'static str> {
        if let Some(&prev) = self.last_seq.get(&member_id) {
            if seq == 0 || seq < prev {
                return Err("announcement sequence went backwards (replayed)");
            }
        }
        if seq > 0 {
            self.last_seq.insert(member_id, seq);
        }
        Ok(())
    }

    fn record_rejection(&mut self, member_id: u64, reason: String) {
        if self.rejections.get(&member_id) != Some(&reason) {
            warn!(member_id, reason = %reason, "Party: a member's announcement was refused");
            self.rejections.insert(member_id, reason);
        }
    }
}

#[must_use]
pub(super) fn same_announcement_payload(
    previous: Option<&Announcement>,
    current: Option<&Announcement>,
) -> bool {
    match (previous, current) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            a.member_id == b.member_id
                && a.puuid == b.puuid
                && a.display_name == b.display_name
                && a.champion_id == b.champion_id
                && a.skin_id == b.skin_id
                && a.chroma_id == b.chroma_id
                && a.identity == b.identity
        }
        _ => false,
    }
}
