use std::collections::HashMap;
use std::fs::Metadata;
use std::os::unix::fs::MetadataExt as _;
use std::path::PathBuf;

use bytes::Bytes;
use serde::{Deserialize, Deserializer, Serialize};

use super::GuildMember;
use super::embed::Embed;

/// The start of 2015, which ids count milliseconds from.
const FLUXER_EPOCH: i64 = 1_420_070_400_000;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Deserialize)]
#[serde(transparent)]
pub struct GuildId(String);

impl GuildId {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Deserialize)]
#[serde(transparent)]
pub struct ChannelId(String);

impl ChannelId {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Names a screen share: the guild and channel it is in, and the voice
/// connection sharing it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct StreamKey(String);

impl StreamKey {
    pub fn new(guild: &GuildId, channel: &ChannelId, connection_id: &str) -> Self {
        Self(format!(
            "{}:{}:{connection_id}",
            guild.as_str(),
            channel.as_str()
        ))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Deserialize)]
#[serde(transparent)]
pub struct UserId(String);

impl UserId {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// When the account was made, which its id starts with.
    pub fn created_at(&self) -> Option<jiff::Timestamp> {
        let id: i64 = self.0.parse().ok()?;
        jiff::Timestamp::from_millisecond((id >> 22) + FLUXER_EPOCH).ok()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Deserialize)]
#[serde(transparent)]
pub struct MessageId(String);

impl MessageId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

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
    pub(super) fn nick_or_display_name<'a>(&'a self, nick: Option<&'a str>) -> &'a str {
        nick.filter(|nick| !nick.is_empty())
            .unwrap_or_else(|| self.display_name())
    }
}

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
    #[serde(default)]
    pub permissions: Option<String>,
}

/// Parses a Fluxer decimal permission bitfield string (e.g. `"131072"`).
pub fn parse_permissions(raw: Option<&str>) -> Option<u64> {
    raw.and_then(|value| value.parse().ok())
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PermissionOverwrite {
    pub id: String,
    /// `0` = role overwrite, `1` = member overwrite.
    #[serde(rename = "type")]
    pub kind: u8,
    #[serde(default)]
    pub allow: Option<String>,
    #[serde(default)]
    pub deny: Option<String>,
}

impl PermissionOverwrite {
    pub fn allow_bits(&self) -> u64 {
        parse_permissions(self.allow.as_deref()).unwrap_or(0)
    }

    pub fn deny_bits(&self) -> u64 {
        parse_permissions(self.deny.as_deref()).unwrap_or(0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(from = "u16")]
pub enum ChannelKind {
    Text,
    DirectMessage,
    Voice,
    Category,
    Announcement,
    Forum,
    Media,
    Link,
    Other(u16),
}

impl From<u16> for ChannelKind {
    fn from(kind: u16) -> Self {
        match kind {
            0 => Self::Text,
            1 => Self::DirectMessage,
            2 => Self::Voice,
            4 => Self::Category,
            5 => Self::Announcement,
            15 => Self::Forum,
            16 => Self::Media,
            998 => Self::Link,
            other => Self::Other(other),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct Channel {
    pub id: ChannelId,
    #[serde(rename = "type")]
    pub kind: ChannelKind,
    pub name: Option<String>,
    pub parent_id: Option<ChannelId>,
    #[serde(default)]
    pub position: i32,
    /// The mic bitrate of a voice channel, unset on older ones.
    #[serde(default)]
    pub bitrate: Option<i64>,
    #[serde(default)]
    pub permission_overwrites: Vec<PermissionOverwrite>,
    #[serde(default)]
    pub recipients: Vec<User>,
    pub last_message_id: Option<MessageId>,
}

impl Channel {
    pub fn dm_recipient(&self) -> Option<&User> {
        self.recipients
            .first()
            .filter(|_| self.kind == ChannelKind::DirectMessage)
    }
}

#[derive(Debug, Default)]
pub struct ChannelTree {
    pub uncategorized: Vec<Channel>,
    pub categories: Vec<Category>,
}

#[derive(Debug)]
pub struct Category {
    pub name: String,
    pub channels: Vec<Channel>,
}

impl ChannelTree {
    pub fn new(mut channels: Vec<Channel>) -> Self {
        channels.sort_by_key(|channel| channel.position);
        let (categories, channels): (Vec<_>, Vec<_>) = channels
            .into_iter()
            .partition(|channel| channel.kind == ChannelKind::Category);

        let slots: HashMap<&ChannelId, usize> = categories
            .iter()
            .enumerate()
            .map(|(slot, category)| (&category.id, slot))
            .collect();
        let mut buckets: Vec<Vec<Channel>> = std::iter::repeat_with(Vec::new)
            .take(categories.len())
            .collect();
        let mut uncategorized = Vec::new();
        for channel in channels {
            match channel
                .parent_id
                .as_ref()
                .and_then(|parent| slots.get(parent))
            {
                Some(&slot) => buckets[slot].push(channel),
                None => uncategorized.push(channel),
            }
        }

        let categories = categories
            .into_iter()
            .zip(buckets)
            .map(|(category, channels)| Category {
                name: category.name.unwrap_or_default(),
                channels,
            })
            .collect();
        Self {
            uncategorized,
            categories,
        }
    }

    pub fn find(&self, id: &ChannelId) -> Option<&Channel> {
        self.uncategorized
            .iter()
            .chain(
                self.categories
                    .iter()
                    .flat_map(|category| &category.channels),
            )
            .find(|channel| channel.id == *id)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(from = "u16")]
pub enum MessageKind {
    Default,
    UserJoin,
    Reply,
    Other(u16),
}

impl From<u16> for MessageKind {
    fn from(kind: u16) -> Self {
        match kind {
            0 => Self::Default,
            7 => Self::UserJoin,
            19 => Self::Reply,
            other => Self::Other(other),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct Message {
    pub id: MessageId,
    pub channel_id: ChannelId,
    #[serde(rename = "type")]
    pub kind: MessageKind,
    pub author: User,
    /// Set when a webhook sent it, and then the author is no real user.
    #[serde(default)]
    pub webhook_id: Option<String>,
    pub content: String,
    pub timestamp: jiff::Timestamp,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    #[serde(default, deserialize_with = "super::embed::lenient_embeds")]
    pub embeds: Vec<Embed>,
    /// The users the content's `<@id>` tags notify.
    #[serde(default)]
    pub mentions: Vec<User>,
    #[serde(default)]
    pub mention_everyone: bool,
    /// The mentioned channels that `@everyone` can see.
    #[serde(default)]
    pub mention_channels: Option<Vec<ChannelMention>>,
    /// Users the content tags without notifying them.
    #[serde(default)]
    pub users: Option<Vec<User>>,
    /// Echoes the nonce this client sent, which ties a live event to a
    /// pending send.
    #[serde(default)]
    pub nonce: Option<String>,
    #[serde(default, deserialize_with = "super::embed::or_default")]
    pub reactions: Vec<super::Reaction>,
    /// The message a reply answers.
    #[serde(default)]
    pub message_reference: Option<MessageReference>,
    /// That message as it is now: `Some(None)` once it was deleted, and
    /// `None` when the server left it out.
    #[serde(default, deserialize_with = "present")]
    pub referenced_message: Option<Option<Box<Message>>>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct MessageReference {
    pub message_id: MessageId,
}

/// What a message being sent answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplyTo {
    pub message: MessageId,
    /// Whether its author gets pinged.
    pub mention: bool,
}

/// Tells a field that was sent as `null` from one that was left out.
fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}

#[derive(Debug, Clone, Deserialize)]
pub struct ChannelMention {
    pub id: ChannelId,
    pub name: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Attachment {
    pub filename: String,
    pub size: u64,
    #[serde(default)]
    pub content_type: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub proxy_url: Option<String>,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
}

/// One voice connection. A `None` channel means it left.
#[derive(Debug, Deserialize)]
pub struct VoiceState {
    pub guild_id: Option<GuildId>,
    pub channel_id: Option<ChannelId>,
    pub connection_id: Option<String>,
    pub member: Option<GuildMember>,
    /// Set by a moderator.
    #[serde(default, rename = "mute")]
    pub guild_mute: bool,
    /// Set by a moderator.
    #[serde(default, rename = "deaf")]
    pub guild_deaf: bool,
    #[serde(default)]
    pub self_mute: bool,
    #[serde(default)]
    pub self_deaf: bool,
    #[serde(default)]
    pub self_stream: bool,
}

#[derive(Debug, Deserialize)]
pub(crate) struct WellKnown {
    pub api_code_version: u32,
    pub endpoints: Endpoints,
    #[serde(default)]
    pub features: InstanceFeatures,
    #[serde(default, deserialize_with = "super::limits::lenient")]
    pub limits: Option<super::limits::LimitConfig>,
    #[serde(default)]
    pub app_public: AppPublic,
}

/// What the server shows anyone, signed in or not.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct AppPublic {
    #[serde(default)]
    pub branding: super::identity::Branding,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct InstanceFeatures {
    #[serde(default)]
    pub self_hosted: bool,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Endpoints {
    pub api: String,
    pub media: String,
    pub gateway: String,
    /// Serves standard emoji images; older instances may not list one.
    #[serde(default)]
    pub static_cdn: Option<String>,
}

#[derive(Debug, Serialize)]
pub(crate) struct LoginRequest<'a> {
    pub login: &'a str,
    pub password: &'a str,
}

#[derive(Debug, Serialize)]
pub(crate) struct TotpRequest<'a> {
    pub code: &'a str,
    pub ticket: &'a str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AttachmentUpload {
    pub filename: String,
    pub content_type: &'static str,
    pub(super) source: AttachmentSource,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum AttachmentSource {
    File(PathBuf, AttachmentFileMetadata),
    Bytes(Bytes),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct AttachmentFileMetadata {
    size: u64,
    device: u64,
    inode: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}

impl From<&Metadata> for AttachmentFileMetadata {
    fn from(metadata: &Metadata) -> Self {
        Self {
            size: metadata.len(),
            device: metadata.dev(),
            inode: metadata.ino(),
            modified: (metadata.mtime(), metadata.mtime_nsec()),
            changed: (metadata.ctime(), metadata.ctime_nsec()),
        }
    }
}

impl AttachmentUpload {
    pub fn new(
        filename: String,
        content_type: &'static str,
        path: PathBuf,
        metadata: &Metadata,
    ) -> Self {
        Self {
            filename,
            content_type,
            source: AttachmentSource::File(path, metadata.into()),
        }
    }

    pub fn from_bytes(filename: String, content_type: &'static str, bytes: Vec<u8>) -> Self {
        Self {
            filename,
            content_type,
            source: AttachmentSource::Bytes(bytes.into()),
        }
    }

    pub fn size(&self) -> u64 {
        match &self.source {
            AttachmentSource::File(_, metadata) => metadata.size,
            AttachmentSource::Bytes(bytes) => bytes.len() as u64,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub(crate) enum LoginResponse {
    Mfa(MfaRequired),
    Token(TokenResponse),
}

#[derive(Debug, Deserialize)]
pub(crate) struct MfaRequired {
    pub ticket: String,
    pub totp: bool,
}

#[derive(Debug, Deserialize)]
pub(crate) struct TokenResponse {
    pub token: String,
    pub user: User,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn tree(channels: serde_json::Value) -> ChannelTree {
        ChannelTree::new(serde_json::from_value(channels).expect("valid channels"))
    }

    fn names(channels: &[Channel]) -> Vec<&str> {
        channels
            .iter()
            .map(|channel| channel.name.as_deref().unwrap_or_default())
            .collect()
    }

    #[test]
    fn groups_channels_under_categories_in_position_order() {
        let tree = tree(json!([
            {"id": "10", "type": 4, "name": "Voice", "position": 2},
            {"id": "11", "type": 2, "name": "lounge", "parent_id": "10", "position": 0},
            {"id": "20", "type": 4, "name": "Text", "position": 1},
            {"id": "21", "type": 0, "name": "random", "parent_id": "20", "position": 1},
            {"id": "22", "type": 0, "name": "general", "parent_id": "20", "position": 0},
            {"id": "30", "type": 5, "name": "news", "position": 0},
            {"id": "31", "type": 0, "name": "orphan", "parent_id": "99", "position": 3},
        ]));

        assert_eq!(names(&tree.uncategorized), ["news", "orphan"]);
        let categories: Vec<_> = tree
            .categories
            .iter()
            .map(|category| (category.name.as_str(), names(&category.channels)))
            .collect();
        assert_eq!(
            categories,
            [
                ("Text", vec!["general", "random"]),
                ("Voice", vec!["lounge"])
            ]
        );
    }

    #[test]
    fn keeps_unknown_channel_types() {
        let tree = tree(json!([{"id": "1", "type": 42, "position": 0}]));
        assert_eq!(tree.uncategorized[0].kind, ChannelKind::Other(42));
    }

    #[test]
    fn parses_a_message_and_skips_unknown_fields() {
        let message: Message = serde_json::from_value(json!({
            "id": "100", "channel_id": "5", "type": 19, "flags": 0,
            "author": {"id": "1", "username": "ame", "global_name": null, "avatar": null},
            "content": "hi", "timestamp": "2026-08-31T09:14:02.000Z",
            "edited_timestamp": null, "pinned": false, "mentions": [], "embeds": [],
            "attachments": [{"id": "9", "filename": "notes.txt", "size": 12}],
        }))
        .expect("message");
        assert_eq!(message.kind, MessageKind::Reply);
        assert_eq!(message.attachments[0].filename, "notes.txt");
        assert_eq!(message.attachments[0].content_type, None);
        assert_eq!(message.timestamp.as_second(), 1_788_167_642);
        assert!(message.referenced_message.is_none());
    }

    #[test]
    fn tells_a_deleted_original_from_one_left_out() {
        let reply = |original: Option<serde_json::Value>| -> Message {
            let mut message = json!({
                "id": "101", "channel_id": "5", "type": 19, "content": "same",
                "author": {"id": "1", "username": "ame"}, "timestamp": "2026-08-31T09:14:02Z",
                "message_reference": {"channel_id": "5", "message_id": "100", "type": 0},
            });
            if let Some(original) = original {
                message["referenced_message"] = original;
            }
            serde_json::from_value(message).expect("reply")
        };
        let loaded = reply(Some(json!({
            "id": "100", "channel_id": "5", "type": 0, "content": "hi",
            "author": {"id": "2", "username": "aria"}, "timestamp": "2026-08-31T09:13:00Z",
        })));
        assert_eq!(loaded.message_reference.unwrap().message_id.as_str(), "100");
        assert!(
            matches!(loaded.referenced_message, Some(Some(message)) if message.content == "hi")
        );
        assert!(matches!(
            reply(Some(json!(null))).referenced_message,
            Some(None)
        ));
        assert!(reply(None).referenced_message.is_none());
    }

    #[test]
    fn parses_a_full_attachment() {
        let attachment: Attachment = serde_json::from_value(json!({
            "id": "9", "filename": "cat.png", "size": 48_213,
            "content_type": "image/png",
            "url": "https://cdn.test/attachments/5/9/cat.png",
            "proxy_url": "https://media.test/attachments/5/9/cat.png?sig=x",
            "width": 1024, "height": null,
            "placeholder": "abc", "flags": 0, "nsfw": false, "duration": null,
        }))
        .expect("attachment");
        assert_eq!(attachment.size, 48_213);
        assert_eq!(attachment.content_type.as_deref(), Some("image/png"));
        assert_eq!(
            attachment.proxy_url.as_deref(),
            Some("https://media.test/attachments/5/9/cat.png?sig=x")
        );
        assert_eq!((attachment.width, attachment.height), (Some(1024), None));
    }

    #[test]
    fn parses_a_voice_state_and_a_leave() {
        let joined: VoiceState = serde_json::from_value(json!({
            "guild_id": "1", "channel_id": "2", "user_id": "3", "connection_id": "c1",
            "session_id": "s", "mute": false, "self_mute": true, "version": 4,
            "member": {"user": {"id": "3", "username": "ame"}, "roles": []},
        }))
        .expect("voice state");
        assert_eq!(joined.channel_id.as_ref().map(ChannelId::as_str), Some("2"));
        assert_eq!(joined.connection_id.as_deref(), Some("c1"));
        assert!(joined.self_mute && !joined.guild_mute && !joined.self_deaf);
        assert_eq!(joined.member.expect("member").user.username, "ame");

        let left: VoiceState = serde_json::from_value(json!({
            "guild_id": "1", "channel_id": null, "connection_id": "c1", "member": null,
        }))
        .expect("leave");
        assert!(left.channel_id.is_none() && left.member.is_none());
    }

    #[test]
    fn login_response_tells_mfa_from_token() {
        let mfa: LoginResponse = serde_json::from_value(json!({
            "mfa": true, "ticket": "t", "allowed_methods": ["totp"],
            "totp": true, "webauthn": false, "backup_codes": true,
        }))
        .expect("mfa response");
        assert!(matches!(
            mfa,
            LoginResponse::Mfa(MfaRequired { totp: true, .. })
        ));

        let token: LoginResponse = serde_json::from_value(json!({
            "token": "flx_x", "user_id": "1", "user": {"id": "1", "username": "ame"},
        }))
        .expect("token response");
        assert!(matches!(token, LoginResponse::Token(_)));
    }
}
