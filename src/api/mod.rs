mod captcha;
mod client;
mod error;
mod gateway;
mod login;
mod upload;

pub use captcha::CaptchaError;
pub use client::{
    Authenticated, Client, ImageUrls, LoginOutcome, Media, MessagePage, Session, TotpChallenge,
};
pub use error::{ApiError, Error, Result};
pub use gateway::{Gateway, GatewayEvent, MemberSearch, MessageEvent, VoiceServer, VoiceSession};
pub use upload::AttachmentUpload;

pub(crate) use fluxer_model::{AccountLimits, CallLimits, EmojiLimits, ShareLimits};
pub use fluxer_model::{
    Attachment, AttachmentLimits, Channel, ChannelId, ChannelKind, ChannelTree, ChunkPresence,
    Embed, EmbedAuthor, EmbedField, EmbedKind, EmbedMedia, Guild, GuildEmoji, GuildId, GuildMember,
    GuildRole, Identity, MemberListItem, MemberListOp, MemberListUpdate, MemberRange, Message,
    MessageId, MessageKind, OverwriteTarget, PermissionOverwrite, Permissions, Profile,
    ProfileMember, Reaction, ReactionChange, ReactionEmoji, Relationship, RelationshipKind,
    ReplyTo, RoleId, StreamKey, User, UserId, UserPresence, VoiceState, attach_presences,
    valid_emoji_name,
};
