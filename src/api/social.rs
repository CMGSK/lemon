use serde::Deserialize;

use super::{GuildId, User, UserId};

#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(from = "u8")]
pub enum RelationshipKind {
    Friend,
    Incoming,
    Outgoing,
    Other,
}

impl From<u8> for RelationshipKind {
    fn from(value: u8) -> Self {
        match value {
            1 => Self::Friend,
            3 => Self::Incoming,
            4 => Self::Outgoing,
            _ => Self::Other,
        }
    }
}

#[derive(Deserialize)]
pub struct Relationship {
    pub id: UserId,
    #[serde(rename = "type")]
    pub kind: RelationshipKind,
    pub user: Option<User>,
    pub nickname: Option<String>,
}

#[derive(Deserialize)]
pub struct UserPresence {
    pub user: PresenceUser,
    pub status: Option<String>,
    pub guild_id: Option<GuildId>,
}

#[derive(Deserialize)]
pub struct PresenceUser {
    pub id: UserId,
}
