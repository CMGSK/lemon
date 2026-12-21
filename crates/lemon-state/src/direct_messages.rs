use std::cmp::Reverse;
use std::collections::HashMap;

use fluxer_model::{Channel, ChannelId, MessageId, UserId};

#[derive(Default)]
pub struct DirectMessages {
    channels: HashMap<ChannelId, Channel>,
}

fn activity(channel: &Channel) -> u64 {
    channel
        .last_message_id
        .map_or(channel.id.get(), MessageId::get)
}

impl DirectMessages {
    pub fn replace(&mut self, snapshot: impl IntoIterator<Item = Channel>) {
        self.channels = snapshot
            .into_iter()
            .filter(|channel| channel.dm_recipient().is_some())
            .map(|channel| (channel.id, channel))
            .collect();
    }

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

    pub fn message(&mut self, id: &ChannelId, message: MessageId) -> bool {
        match self.channels.get_mut(id) {
            Some(channel) if message.get() > activity(channel) => {
                channel.last_message_id = Some(message);
                true
            }
            _ => false,
        }
    }

    pub fn remove(&mut self, id: &ChannelId) -> bool {
        self.channels.remove(id).is_some()
    }

    pub fn get(&self, id: &ChannelId) -> Option<&Channel> {
        self.channels.get(id)
    }

    pub fn contains(&self, id: &ChannelId) -> bool {
        self.channels.contains_key(id)
    }

    pub fn is_empty(&self) -> bool {
        self.channels.is_empty()
    }

    pub fn with(&self, user: &UserId) -> Option<&Channel> {
        self.channels.values().find(|channel| {
            channel
                .dm_recipient()
                .is_some_and(|recipient| &recipient.id == user)
        })
    }

    pub fn recent(&self) -> Vec<&Channel> {
        let mut channels: Vec<_> = self.channels.values().collect();
        channels.sort_unstable_by_key(|channel| (Reverse(activity(channel)), channel.id));
        channels
    }
}
