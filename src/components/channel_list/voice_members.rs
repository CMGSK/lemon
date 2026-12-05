use std::collections::HashMap;

use gpui_kit::*;

use crate::api::{ChannelId, GuildId, Media, VoiceState};
use crate::components::chat::Author;
use crate::voice::VoiceCall;

use super::voice_member_row::VoiceMemberRow;

/// Who is in which voice channel. Keyed by voice connection, since one user
/// can connect more than once.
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

impl VoiceMembers {
    pub fn replace_guild(&mut self, guild: &GuildId, states: Vec<VoiceState>, media: &Media) {
        self.connections
            .retain(|_, connected| connected.guild.as_ref() != Some(guild));
        for state in states {
            self.apply(state, media);
        }
    }

    pub fn apply(&mut self, state: VoiceState, media: &Media) {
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

    /// Whoever is in the channel, under its row. Who is speaking is only
    /// known for the call this session is in.
    pub fn render(&self, channel: &ChannelId, call: Option<&VoiceCall>) -> Option<AnyElement> {
        let mut members: Vec<_> = self
            .connections
            .iter()
            .filter(|(_, connected)| connected.channel == *channel)
            .collect();
        if members.is_empty() {
            return None;
        }
        members.sort_by(|a, b| (&a.1.author.name, a.0).cmp(&(&b.1.author.name, b.0)));
        let speaking = |id: &String| call.is_some_and(|call| call.speaking().contains(id));
        let current = |id: &String| call.and_then(VoiceCall::connection_id) == Some(id.as_str());
        let rows = members.into_iter().map(|(connection_id, connected)| {
            VoiceMemberRow::new(
                SharedString::from(connection_id.clone()),
                connected.author.clone(),
            )
            .muted(connected.muted, connected.deafened)
            .speaking(speaking(connection_id))
            .current(current(connection_id))
        });
        // Fluxer indents the list 1.5rem, putting avatars 1rem past channel icons.
        let list = div()
            .mt_1()
            .ml_6()
            .mr_2()
            .flex()
            .flex_col()
            .gap(px(2.))
            .children(rows);
        Some(list.into_any_element())
    }
}
