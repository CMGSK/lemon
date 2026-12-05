use std::collections::HashMap;

use gpui_kit::*;

use crate::api::{ChannelId, GuildId, Media, VoiceState};
use crate::components::chat::Author;

/// Who is in which voice channel. Keyed by voice connection, since one user
/// can connect more than once. Shared by the channel list and the call view.
#[derive(Default)]
pub struct VoiceMembers {
    connections: HashMap<String, Connected>,
}

struct Connected {
    guild: Option<GuildId>,
    channel: ChannelId,
    author: Author,
    muted: bool,
    deafened: bool,
}

/// Someone connected to a voice channel.
pub struct VoiceMember {
    pub connection_id: SharedString,
    pub author: Author,
    pub muted: bool,
    pub deafened: bool,
}

impl VoiceMembers {
    pub fn replace_guild(
        &mut self,
        guild: &GuildId,
        states: Vec<VoiceState>,
        media: &Media,
        cx: &mut Context<Self>,
    ) {
        self.connections
            .retain(|_, connected| connected.guild.as_ref() != Some(guild));
        for state in states {
            self.update_connection(state, media);
        }
        cx.notify();
    }

    pub fn apply(&mut self, state: VoiceState, media: &Media, cx: &mut Context<Self>) {
        self.update_connection(state, media);
        cx.notify();
    }

    fn update_connection(&mut self, state: VoiceState, media: &Media) {
        let Some(connection_id) = state.connection_id else {
            return;
        };
        let known = self.connections.remove(&connection_id);
        let Some(channel) = state.channel_id else {
            return;
        };
        let author = match (state.member, known) {
            (Some(member), _) => Author::new(&member.user, media),
            (None, Some(known)) => known.author,
            (None, None) => return,
        };
        let connected = Connected {
            guild: state.guild_id,
            channel,
            author,
            muted: state.guild_mute || state.self_mute,
            deafened: state.guild_deaf || state.self_deaf,
        };
        self.connections.insert(connection_id, connected);
    }

    /// Whoever is in the channel, by name.
    pub fn in_channel(&self, channel: &ChannelId) -> Vec<VoiceMember> {
        let mut members: Vec<_> = self
            .connections
            .iter()
            .filter(|(_, connected)| connected.channel == *channel)
            .collect();
        members.sort_by(|a, b| (&a.1.author.name, a.0).cmp(&(&b.1.author.name, b.0)));
        members
            .into_iter()
            .map(|(connection_id, connected)| VoiceMember {
                connection_id: connection_id.clone().into(),
                author: connected.author.clone(),
                muted: connected.muted,
                deafened: connected.deafened,
            })
            .collect()
    }
}
