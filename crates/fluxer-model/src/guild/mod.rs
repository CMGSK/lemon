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
