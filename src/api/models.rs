use std::collections::HashMap;
use std::fs::Metadata;
use std::os::unix::fs::MetadataExt as _;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::GuildMember;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Deserialize)]
#[serde(transparent)]
pub struct GuildId(String);

impl GuildId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Deserialize)]
#[serde(transparent)]
pub struct ChannelId(String);

impl ChannelId {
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
    #[serde(default)]
    pub(super) traits: Vec<String>,
}

impl User {
    pub fn display_name(&self) -> &str {
        self.global_name.as_deref().unwrap_or(&self.username)
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct Guild {
    pub id: GuildId,
    pub name: String,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub banner: Option<String>,
    #[serde(default)]
    pub(super) features: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(from = "u16")]
pub enum ChannelKind {
    Text,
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
    pub content: String,
    pub timestamp: jiff::Timestamp,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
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
}

#[derive(Debug, Deserialize)]
pub(crate) struct WellKnown {
    pub api_code_version: u32,
    pub endpoints: Endpoints,
    pub(super) limits: Option<LimitConfig>,
}

#[derive(Debug, Deserialize)]
pub(super) struct LimitConfig {
    #[serde(default)]
    rules: Vec<LimitRule>,
}

#[derive(Debug, Deserialize)]
struct LimitRule {
    filters: Option<LimitFilters>,
    overrides: AttachmentLimitOverrides,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LimitFilters {
    #[serde(default)]
    traits: Vec<String>,
    #[serde(default)]
    guild_features: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct AttachmentLimitOverrides {
    max_attachment_file_size: Option<i64>,
    max_attachments_per_message: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AttachmentLimits {
    pub max_file_size: u64,
    pub max_count: usize,
}

impl Default for AttachmentLimits {
    fn default() -> Self {
        // Fluxer omits values equal to its release defaults from discovery.
        Self {
            max_file_size: 25 * 1024 * 1024,
            max_count: 10,
        }
    }
}

impl LimitConfig {
    pub(super) fn attachment_limits(
        &self,
        traits: &[String],
        guild_features: &[String],
    ) -> AttachmentLimits {
        let defaults = AttachmentLimits::default();
        let mut base = defaults;
        let mut raised = AttachmentLimits {
            max_file_size: 0,
            max_count: 0,
        };

        // Rules with no conditions replace the base limits.
        // Rules whose account and guild conditions match can only raise limits.
        for rule in &self.rules {
            let size = rule
                .overrides
                .max_attachment_file_size
                .map_or(Some(defaults.max_file_size), |size| {
                    u64::try_from(size).ok()
                });
            let count = rule
                .overrides
                .max_attachments_per_message
                .map_or(Some(defaults.max_count), |count| {
                    usize::try_from(count).ok()
                });
            if let Some(filters) = &rule.filters
                && !(filters.traits.is_empty() && filters.guild_features.is_empty())
            {
                if filters
                    .traits
                    .iter()
                    .all(|required| traits.iter().any(|t| t.eq_ignore_ascii_case(required)))
                    && filters
                        .guild_features
                        .iter()
                        .all(|required| guild_features.contains(required))
                {
                    raised.max_file_size = raised.max_file_size.max(size.unwrap_or(0));
                    raised.max_count = raised.max_count.max(count.unwrap_or(0));
                }
            } else {
                base.max_file_size = size.unwrap_or(base.max_file_size);
                base.max_count = count.unwrap_or(base.max_count);
            }
        }
        AttachmentLimits {
            max_file_size: base.max_file_size.max(raised.max_file_size),
            max_count: base.max_count.max(raised.max_count),
        }
    }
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

#[derive(Debug, Serialize)]
pub(crate) struct SendMessageRequest<'a> {
    pub content: &'a str,
    pub nonce: &'a str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AttachmentUpload {
    pub filename: String,
    pub content_type: &'static str,
    pub(super) path: PathBuf,
    file: AttachmentFileMetadata,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct AttachmentFileMetadata {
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
            path,
            file: metadata.into(),
        }
    }

    pub fn size(&self) -> u64 {
        self.file.size
    }

    pub(super) fn matches_file(&self, metadata: &Metadata) -> bool {
        self.file == AttachmentFileMetadata::from(metadata)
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

    #[test]
    fn resolves_attachment_limits_from_matching_discovery_rules() {
        let discovery: WellKnown = serde_json::from_value(json!({
            "api_code_version": 1,
            "endpoints": {
                "api": "https://example.test/api",
                "media": "https://example.test/media",
                "gateway": "wss://example.test/gateway"
            },
            "limits": {
                "version": 2,
                "rules": [
                    {
                        "id": "premium",
                        "filters": { "traits": ["premium"] },
                        "overrides": {
                            "max_attachment_file_size": 524288000,
                            "max_attachments_per_message": 12
                        }
                    },
                    {
                        "id": "guild",
                        "filters": { "traits": ["premium"], "guildFeatures": ["UPLOADS"] },
                        "overrides": {
                            "max_attachment_file_size": -1,
                            "max_attachments_per_message": 15
                        }
                    },
                    {
                        "id": "default",
                        "overrides": { "max_attachments_per_message": 4 }
                    }
                ]
            }
        }))
        .unwrap();
        let limits = discovery.limits.unwrap();

        assert_eq!(
            limits.attachment_limits(&[], &["UPLOADS".into()]),
            AttachmentLimits {
                max_file_size: 25 * 1024 * 1024,
                max_count: 4,
            }
        );
        assert_eq!(
            limits.attachment_limits(&["premium".into()], &[]),
            AttachmentLimits {
                max_file_size: 500 * 1024 * 1024,
                max_count: 12,
            }
        );
        assert_eq!(
            limits.attachment_limits(&["premium".into()], &["UPLOADS".into()]),
            AttachmentLimits {
                max_file_size: 500 * 1024 * 1024,
                max_count: 15,
            }
        );
    }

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
