//! Who someone is across every guild: their account, profile and friends.

mod profile;
mod social;

use serde::Deserialize;

use crate::UserId;

pub use profile::{Profile, ProfileBanner, ProfileMember};
pub use social::{Relationship, RelationshipKind, UserPresence};

#[derive(Debug, Clone, Deserialize)]
pub struct User {
    pub id: UserId,
    pub username: String,
    pub global_name: Option<String>,
    /// Hash of the uploaded avatar. `None` means the default one.
    #[serde(default)]
    pub avatar: Option<String>,
    /// The main color of the avatar.
    #[serde(default)]
    pub avatar_color: Option<u32>,
    #[serde(default)]
    pub traits: Vec<String>,
}

impl User {
    pub fn display_name(&self) -> &str {
        self.global_name.as_deref().unwrap_or(&self.username)
    }

    /// How a guild shows them: their nick there, unless it is empty.
    pub(crate) fn nick_or_display_name<'a>(&'a self, nick: Option<&'a str>) -> &'a str {
        nick.filter(|nick| !nick.is_empty())
            .unwrap_or_else(|| self.display_name())
    }
}
