//! Fluxer's wire types, as the REST API and the gateway send them.
//!
//! Nothing here does I/O: every type is plain data parsed with serde.

mod guild;
mod id;
mod instance;
mod lenient;
mod limits;
mod message;
mod user;
mod voice;

pub use guild::{
    Category, Channel, ChannelChange, ChannelKind, ChannelTree, ChunkPresence, Guild, GuildEmoji,
    GuildEmojisUpdate, GuildMember, GuildRole, MemberListItem, MemberListOp, MemberListUpdate,
    MemberRange, MembersChunk, OverwriteTarget, PermissionOverwrite, Permissions, RoleChange,
    attach_presences, valid_emoji_name,
};
pub use id::{ChannelId, GuildId, MessageId, RoleId, UserId};
pub use instance::{AppPublic, Branding, Endpoints, Identity, InstanceFeatures, WellKnown};
pub use limits::{
    AccountLimits, AttachmentLimits, CallLimits, EmojiLimits, LimitConfig, ShareLimits,
};
pub use message::{
    Attachment, ClearedReactions, Embed, EmbedAuthor, EmbedField, EmbedKind, EmbedMedia,
    ManyReactions, Message, MessageKind, OneReaction, Reaction, ReactionChange, ReactionEmoji,
    ReactionEvent, ReplyTo,
};
pub use user::{
    Profile, ProfileBanner, ProfileMember, Relationship, RelationshipKind, User, UserPresence,
};
pub use voice::{StreamKey, VoiceState};
