//! Message reactions: the emoji a reaction is made of, the tally a message
//! carries, and the live events that change it.

use serde::Deserialize;

use super::embed::or_default;
use super::models::{ChannelId, MessageId, UserId};

/// A unicode emoji, or a custom one when `id` is set.
#[derive(Debug, Clone, Deserialize)]
pub struct ReactionEmoji {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default, deserialize_with = "or_default")]
    pub name: String,
    #[serde(default, deserialize_with = "or_default")]
    pub animated: bool,
}

impl ReactionEmoji {
    pub fn unicode(emoji: impl Into<String>) -> Self {
        Self {
            id: None,
            name: emoji.into(),
            animated: false,
        }
    }

    /// The emoji as the reaction routes name it, percent-encoded: the
    /// character itself, or `name:id` for a custom one.
    pub fn path_segment(&self) -> String {
        let raw = match &self.id {
            Some(id) => format!("{}:{id}", self.name),
            None => self.name.clone(),
        };
        encode_component(&raw)
    }
}

/// Custom emoji match by id, since a rename keeps the emoji; unicode ones by
/// the character.
impl PartialEq for ReactionEmoji {
    fn eq(&self, other: &Self) -> bool {
        match (&self.id, &other.id) {
            (Some(a), Some(b)) => a == b,
            (None, None) => self.name == other.name,
            _ => false,
        }
    }
}

impl Eq for ReactionEmoji {}

/// One emoji's tally on a message.
#[derive(Debug, Clone, Deserialize)]
pub struct Reaction {
    pub emoji: ReactionEmoji,
    #[serde(default, deserialize_with = "or_default")]
    pub count: u32,
    /// Whether this account is among those who reacted.
    #[serde(default, deserialize_with = "or_default")]
    pub me: bool,
}

/// A live change to a message's reactions.
pub enum ReactionChange {
    Added {
        user: UserId,
        emoji: ReactionEmoji,
    },
    Removed {
        user: UserId,
        emoji: ReactionEmoji,
    },
    /// Every reaction of this emoji went.
    ClearedEmoji(ReactionEmoji),
    /// Every reaction went.
    Cleared,
}

pub struct ReactionEvent {
    pub channel_id: ChannelId,
    pub message_id: MessageId,
    pub changes: Vec<ReactionChange>,
}

#[derive(Deserialize)]
pub(super) struct OneReaction {
    channel_id: ChannelId,
    message_id: MessageId,
    user_id: UserId,
    emoji: ReactionEmoji,
}

impl OneReaction {
    pub(super) fn into_event(self, added: bool) -> ReactionEvent {
        let (user, emoji) = (self.user_id, self.emoji);
        let change = if added {
            ReactionChange::Added { user, emoji }
        } else {
            ReactionChange::Removed { user, emoji }
        };
        ReactionEvent {
            channel_id: self.channel_id,
            message_id: self.message_id,
            changes: vec![change],
        }
    }
}

#[derive(Deserialize)]
pub(super) struct ManyReactions {
    channel_id: ChannelId,
    message_id: MessageId,
    #[serde(default)]
    reactions: Vec<ManyEntry>,
}

#[derive(Deserialize)]
struct ManyEntry {
    user_id: UserId,
    emoji: ReactionEmoji,
}

impl From<ManyReactions> for ReactionEvent {
    fn from(many: ManyReactions) -> Self {
        Self {
            channel_id: many.channel_id,
            message_id: many.message_id,
            changes: many
                .reactions
                .into_iter()
                .map(|entry| ReactionChange::Added {
                    user: entry.user_id,
                    emoji: entry.emoji,
                })
                .collect(),
        }
    }
}

#[derive(Deserialize)]
pub(super) struct ClearedReactions {
    channel_id: ChannelId,
    message_id: MessageId,
    #[serde(default)]
    emoji: Option<ReactionEmoji>,
}

impl From<ClearedReactions> for ReactionEvent {
    fn from(cleared: ClearedReactions) -> Self {
        let change = match cleared.emoji {
            Some(emoji) => ReactionChange::ClearedEmoji(emoji),
            None => ReactionChange::Cleared,
        };
        Self {
            channel_id: cleared.channel_id,
            message_id: cleared.message_id,
            changes: vec![change],
        }
    }
}

/// Percent-encodes everything but the characters a URI component keeps.
fn encode_component(raw: &str) -> String {
    let mut encoded = String::with_capacity(raw.len() * 3);
    for byte in raw.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_unicode_and_custom_emoji_for_the_path() {
        assert_eq!(ReactionEmoji::unicode("👍").path_segment(), "%F0%9F%91%8D");
        let custom = ReactionEmoji {
            id: Some("123".into()),
            name: "lemon".into(),
            animated: false,
        };
        assert_eq!(custom.path_segment(), "lemon%3A123");
    }

    #[test]
    fn reads_null_fields_as_empty() {
        let reaction: Reaction = serde_json::from_str(
            r#"{"emoji":{"id":null,"name":"🍋","animated":null},"count":2,"me":null}"#,
        )
        .unwrap();
        assert_eq!(reaction.emoji, ReactionEmoji::unicode("🍋"));
        assert_eq!(reaction.count, 2);
        assert!(!reaction.me);
    }

    #[test]
    fn custom_emoji_match_by_id_across_renames() {
        let old = ReactionEmoji {
            id: Some("9".into()),
            name: "old".into(),
            animated: false,
        };
        let renamed = ReactionEmoji {
            name: "new".into(),
            ..old.clone()
        };
        assert_eq!(old, renamed);
        assert_ne!(old, ReactionEmoji::unicode("old"));
    }
}
