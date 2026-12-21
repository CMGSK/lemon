//! A guild and what it holds: channels, members, roles, permissions and emoji.

mod channel;
mod emoji;
mod members;
mod permissions;

use serde::Deserialize;

use crate::{GuildId, UserId};

pub use channel::{Category, Channel, ChannelChange, ChannelKind, ChannelTree};
pub use emoji::{GuildEmoji, GuildEmojisUpdate, valid_name as valid_emoji_name};
pub use members::{
    ChunkPresence, GuildMember, GuildRole, MemberListItem, MemberListOp, MemberListUpdate,
    MemberRange, MembersChunk, RoleChange, attach_presences,
};
pub use permissions::{OverwriteTarget, PermissionOverwrite, Permissions};

#[derive(Debug, Clone, Deserialize)]
pub struct Guild {
    pub id: GuildId,
    pub name: String,
    #[serde(default)]
    pub features: Vec<String>,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub banner: Option<String>,
    #[serde(default)]
    pub owner_id: Option<UserId>,
    #[serde(default, deserialize_with = "crate::lenient::unreadable_as_default")]
    pub permissions: Option<Permissions>,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn odd_permission_fields_read_as_none_without_losing_the_rest() {
        let guild = |permissions| -> Guild {
            serde_json::from_value(json!({"id": "1", "name": "g", "permissions": permissions}))
                .unwrap()
        };
        assert_eq!(
            guild(json!("8")).permissions,
            Some(Permissions::ADMINISTRATOR)
        );
        assert_eq!(guild(json!(null)).permissions, None);
        assert_eq!(guild(json!("lots")).permissions, None);

        let channel: Channel = serde_json::from_value(json!({
            "id": "2", "type": 0,
            "permission_overwrites": [
                {"id": "1", "type": 0, "deny": "8"},
                {"id": "3", "type": 9, "deny": "8"},
                {"id": "4", "type": 1, "deny": "lots"},
            ],
        }))
        .unwrap();
        assert_eq!(channel.permission_overwrites.len(), 1);
    }
}
