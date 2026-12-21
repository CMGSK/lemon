//! Fluxer's wire types, as the REST API and the gateway send them.
//!
//! Nothing here does I/O: every type is plain data parsed with serde.

mod account_limits;
mod attachment_limits;
mod embed;
mod guild_emoji;
mod identity;
mod limits;
mod members;
mod models;
mod profile;
mod reaction;
mod share_limits;
mod social;
mod voice_bitrate;

pub use account_limits::{AccountLimits, CallLimits, EmojiLimits};
pub use attachment_limits::AttachmentLimits;
pub use embed::{Embed, EmbedAuthor, EmbedField, EmbedKind, EmbedMedia};
pub use guild_emoji::{
    CREATE_EXPRESSIONS, GuildEmoji, GuildEmojisUpdate, MANAGE_EXPRESSIONS,
    valid_name as valid_emoji_name,
};
pub use identity::{Branding, Identity};
pub use limits::LimitConfig;
pub use members::{
    ChunkPresence, GuildMember, GuildRole, MemberListItem, MemberListOp, MemberListUpdate,
    MemberRange, MembersChunk, attach_presences,
};
pub use models::{
    Attachment, Channel, ChannelId, ChannelKind, ChannelTree, Endpoints, Guild, GuildId, Message,
    MessageId, MessageKind, PermissionOverwrite, ReplyTo, StreamKey, User, UserId, VoiceState,
    WellKnown, parse_permissions,
};
pub use profile::{Profile, ProfileBanner, ProfileMember};
pub use reaction::{
    ClearedReactions, ManyReactions, OneReaction, Reaction, ReactionChange, ReactionEmoji,
    ReactionEvent,
};
pub use share_limits::ShareLimits;
pub use social::{Relationship, RelationshipKind, UserPresence};
