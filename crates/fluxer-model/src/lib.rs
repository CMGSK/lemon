//! Fluxer's wire types, as the REST API and the gateway send them.
//!
//! Nothing here does I/O: every type is plain data parsed with serde.

mod account_limits;
mod attachment_limits;
mod embed;
mod guild_emoji;
mod id;
mod identity;
mod lenient;
mod limits;
mod members;
mod models;
mod permissions;
mod profile;
mod reaction;
mod share_limits;
mod social;
mod voice_bitrate;

pub use account_limits::{AccountLimits, CallLimits, EmojiLimits};
pub use attachment_limits::AttachmentLimits;
pub use embed::{Embed, EmbedAuthor, EmbedField, EmbedKind, EmbedMedia};
pub use guild_emoji::{GuildEmoji, GuildEmojisUpdate, valid_name as valid_emoji_name};
pub use id::{ChannelId, GuildId, MessageId, RoleId, UserId};
pub use identity::{Branding, Identity};
pub use limits::LimitConfig;
pub use members::{
    ChunkPresence, GuildMember, GuildRole, MemberListItem, MemberListOp, MemberListUpdate,
    MemberRange, MembersChunk, attach_presences,
};
pub use models::{
    Attachment, Channel, ChannelKind, ChannelTree, Endpoints, Guild, Message, MessageKind, ReplyTo,
    StreamKey, User, VoiceState, WellKnown,
};
pub use permissions::{OverwriteTarget, PermissionOverwrite, Permissions};
pub use profile::{Profile, ProfileBanner, ProfileMember};
pub use reaction::{
    ClearedReactions, ManyReactions, OneReaction, Reaction, ReactionChange, ReactionEmoji,
    ReactionEvent,
};
pub use share_limits::ShareLimits;
pub use social::{Relationship, RelationshipKind, UserPresence};
