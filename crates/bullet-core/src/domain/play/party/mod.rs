use serde::{Deserialize, Serialize};

use crate::identity::IdentityLoadout;
use crate::phase::GamePhase;
use crate::selection::{ChampionId, ChromaId, SkinId};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamMember {
    pub puuid: String,
    pub champion_id: ChampionId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PartyPeer {
    pub member_id: u64,
    pub puuid: String,
    #[serde(default)]
    pub display_name: String,
    pub champion_id: ChampionId,
    pub skin_id: SkinId,
    pub chroma_id: Option<ChromaId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity: Option<IdentityLoadout>,
}

impl PartyPeer {
    #[must_use]
    pub fn entry_id(&self) -> u32 {
        self.chroma_id.unwrap_or(self.skin_id)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PartyStatus {
    #[default]
    Off,

    Unavailable {
        reason: String,
    },

    Connecting,

    Connected {
        members: usize,
    },

    Error {
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PeerRejection {
    Ourselves,

    NotATeammate,

    ChampionMismatch { real: ChampionId },

    BaseSkin,

    Disputed,

    OwnChampion,
}

pub type VerifiedParty = (Vec<(ChampionId, u32)>, Vec<(u64, PeerRejection)>);

#[must_use]
pub fn verified_party_skins(
    peers: &[PartyPeer],
    team: &[TeamMember],
    local_puuid: Option<&str>,
) -> VerifiedParty {
    let mut accepted: Vec<(ChampionId, u32)> = Vec::new();
    let mut rejected = Vec::new();
    let own_champion = local_puuid
        .and_then(|me| team.iter().find(|t| t.puuid == me))
        .map(|me| me.champion_id);

    for peer in peers {
        if local_puuid.is_some_and(|me| me == peer.puuid) {
            rejected.push((peer.member_id, PeerRejection::Ourselves));
            continue;
        }
        if peers
            .iter()
            .any(|other| other.member_id != peer.member_id && other.puuid == peer.puuid)
        {
            rejected.push((peer.member_id, PeerRejection::Disputed));
            continue;
        }
        let Some(teammate) = team.iter().find(|t| t.puuid == peer.puuid) else {
            rejected.push((peer.member_id, PeerRejection::NotATeammate));
            continue;
        };
        if teammate.champion_id != peer.champion_id {
            rejected.push((
                peer.member_id,
                PeerRejection::ChampionMismatch {
                    real: teammate.champion_id,
                },
            ));
            continue;
        }
        if own_champion == Some(peer.champion_id) {
            rejected.push((peer.member_id, PeerRejection::OwnChampion));
            continue;
        }
        let entry = peer.entry_id();
        if entry == peer.champion_id * 1000 {
            rejected.push((peer.member_id, PeerRejection::BaseSkin));
            continue;
        }
        if !accepted
            .iter()
            .any(|(champion, _)| *champion == peer.champion_id)
        {
            accepted.push((peer.champion_id, entry));
        }
    }

    accepted.sort_unstable();
    (accepted, rejected)
}

#[must_use]
pub fn party_fingerprint(accepted: &[(ChampionId, u32)]) -> u64 {
    if accepted.is_empty() {
        return 0;
    }
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for (champion, entry) in accepted {
        for byte in champion
            .to_le_bytes()
            .into_iter()
            .chain(entry.to_le_bytes())
        {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    hash.max(1)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PartySummary {
    pub members: usize,
    pub teammate_skins: usize,
}

#[must_use]
pub fn party_summary(
    status: &PartyStatus,
    peers: &[PartyPeer],
    team: &[TeamMember],
    local_puuid: Option<&str>,
) -> Option<PartySummary> {
    let PartyStatus::Connected { members } = status else {
        return None;
    };
    Some(PartySummary {
        members: *members,
        teammate_skins: verified_party_skins(peers, team, local_puuid).0.len(),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PartyRequest {
    Join,
    Leave,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PartyAction {
    Join,
    Leave,
    Remove { puuid: String },
    Restore { puuid: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LobbyParty {
    pub party_id: String,
    pub members: usize,
}

#[must_use]
pub fn lobby_room(
    current: Option<&str>,
    lobby: Option<&LobbyParty>,
    phase: GamePhase,
) -> Option<String> {
    match lobby {
        Some(lobby) if lobby.members >= 2 && !lobby.party_id.is_empty() => {
            Some(lobby.party_id.clone())
        }
        Some(_) => None,
        None if phase.is_between_matches() => None,
        None => current.map(str::to_owned),
    }
}

#[must_use]
pub fn may_ask_to_share(phase: GamePhase) -> bool {
    matches!(phase, GamePhase::Lobby | GamePhase::EndOfGame)
}

#[cfg(test)]
mod tests;
