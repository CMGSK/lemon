//! The channels of a guild or a DM, and how a guild groups them.

use std::collections::HashMap;

use serde::Deserialize;

use crate::{ChannelId, MessageId, PermissionOverwrite, User};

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
    #[serde(default, deserialize_with = "crate::lenient::list")]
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
}
