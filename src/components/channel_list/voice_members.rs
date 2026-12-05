use std::collections::{HashMap, HashSet};

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::api::{ChannelId, GuildId, Media, VoiceState};
use crate::components::chat::Author;
use crate::components::user_avatar::UserAvatar;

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

    /// Who is speaking is only known for the call this session is in.
    pub fn render(
        &self,
        channel: &ChannelId,
        speaking: Option<&HashSet<String>>,
        cx: &App,
    ) -> Vec<AnyElement> {
        let mut members: Vec<_> = self
            .connections
            .iter()
            .filter(|(_, connected)| connected.channel == *channel)
            .collect();
        members.sort_by(|a, b| (&a.1.author.name, a.0).cmp(&(&b.1.author.name, b.0)));
        members
            .into_iter()
            .map(|(connection_id, connected)| {
                let author = &connected.author;
                let ring = match speaking.is_some_and(|speaking| speaking.contains(connection_id)) {
                    true => cx.theme().success,
                    false => transparent_black(),
                };
                let avatar = UserAvatar::new(author.name.clone(), author.avatar.clone());
                div()
                    .id(SharedString::from(connection_id.clone()))
                    .flex()
                    .items_center()
                    .gap_2()
                    .pl_8()
                    .pr_2()
                    .py_0p5()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(
                        div()
                            .rounded_full()
                            .border_2()
                            .border_color(ring)
                            .child(avatar.size(px(20.))),
                    )
                    .child(div().flex_1().truncate().child(author.name.clone()))
                    .when(connected.muted, |row| {
                        row.child(Icon::new(IconName::MicOff).small())
                    })
                    .when(connected.deafened, |row| {
                        row.child(Icon::new(IconName::HeadphoneOff).small())
                    })
                    .into_any_element()
            })
            .collect()
    }
}
