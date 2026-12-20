use serde::Deserialize;

use super::{User, UserId};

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
    #[serde(default)]
    pub mobile: bool,
}

impl UserPresence {
    pub fn reported_status(&self) -> Option<(&UserId, &str, bool)> {
        Some((&self.user.id, self.status.as_deref()?, self.mobile))
    }
}

#[derive(Deserialize)]
pub struct PresenceUser {
    pub id: UserId,
}
