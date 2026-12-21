//! The direct messages Home lists, most recently active first.
//!
//! The list is filled from the gateway's ready payload and kept current by
//! channel events and new messages. Those can arrive in any order, so a
//! conversation's activity only moves forward.

use std::cmp::Reverse;
use std::collections::HashMap;

use fluxer_model::{Channel, ChannelId, MessageId, UserId};

#[derive(Default)]
pub struct DirectMessages {
    channels: HashMap<ChannelId, Channel>,
}

/// When a conversation last saw a message, or when it opened if it has none.
fn activity(channel: &Channel) -> u64 {
    channel
        .last_message_id
        .map_or(channel.id.get(), MessageId::get)
}

impl DirectMessages {
    /// Replaces the list with the direct messages in `snapshot`. Group and
    /// guild channels are left out.
    pub fn replace(&mut self, snapshot: impl IntoIterator<Item = Channel>) {
        self.channels = snapshot
            .into_iter()
            .filter(|channel| channel.dm_recipient().is_some())
            .map(|channel| (channel.id, channel))
            .collect();
    }

    /// Adds or updates a conversation. An update that knows of an older last
    /// message keeps the newer one. Returns false for anything but a direct
    /// message, which is left out.
    pub fn upsert(&mut self, mut channel: Channel) -> bool {
        if channel.dm_recipient().is_none() {
            return false;
        }
        if let Some(old) = self.channels.get(&channel.id)
            && activity(old) > activity(&channel)
        {
            channel.last_message_id = old.last_message_id;
        }
        self.channels.insert(channel.id, channel);
        true
    }

    /// Records `message` in conversation `id`. Returns whether that moved the
    /// conversation, which an older message or an unknown channel does not.
    pub fn message(&mut self, id: &ChannelId, message: MessageId) -> bool {
        match self.channels.get_mut(id) {
            Some(channel) if message.get() > activity(channel) => {
                channel.last_message_id = Some(message);
                true
            }
            _ => false,
        }
    }

    /// Returns whether `id` was listed.
    pub fn remove(&mut self, id: &ChannelId) -> bool {
        self.channels.remove(id).is_some()
    }

    pub fn contains(&self, id: &ChannelId) -> bool {
        self.channels.contains_key(id)
    }

    pub fn is_empty(&self) -> bool {
        self.channels.is_empty()
    }

    /// The conversation with `user`, if one is listed.
    pub fn with(&self, user: &UserId) -> Option<&Channel> {
        self.channels.values().find(|channel| {
            channel
                .dm_recipient()
                .is_some_and(|recipient| &recipient.id == user)
        })
    }

    /// Every conversation, most recently active first. Ties go to the lower
    /// channel id, so the order never flickers between renders.
    pub fn recent(&self) -> Vec<&Channel> {
        let mut channels: Vec<_> = self.channels.values().collect();
        channels.sort_unstable_by_key(|channel| (Reverse(activity(channel)), channel.id));
        channels
    }
}
