//! Messages and what they carry: attachments, embeds and reactions.

mod attachment;
mod embed;
mod reaction;

use serde::{Deserialize, Deserializer};

use crate::{ChannelId, MessageId, User};

pub use attachment::Attachment;
pub use embed::{Embed, EmbedAuthor, EmbedField, EmbedKind, EmbedMedia};
pub use reaction::{
    ClearedReactions, ManyReactions, OneReaction, Reaction, ReactionChange, ReactionEmoji,
    ReactionEvent,
};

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
    /// When it was last edited, which orders versions of it.
    #[serde(default)]
    pub edited_timestamp: Option<jiff::Timestamp>,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    #[serde(default, deserialize_with = "crate::lenient::list")]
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
    #[serde(default, deserialize_with = "crate::lenient::or_default")]
    pub reactions: Vec<Reaction>,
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

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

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
        assert_eq!(
            loaded.message_reference.unwrap().message_id,
            MessageId::new(100)
        );
        assert!(
            matches!(loaded.referenced_message, Some(Some(message)) if message.content == "hi")
        );
        assert!(matches!(
            reply(Some(json!(null))).referenced_message,
            Some(None)
        ));
        assert!(reply(None).referenced_message.is_none());
    }
}
