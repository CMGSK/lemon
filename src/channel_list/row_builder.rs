use std::collections::{HashMap, HashSet};

use gpui_kit::{AppContext as _, Context, Entity, SharedString};

use super::voice_member_row::LiveVoiceMemberRow;
use super::voice_row::{Face, VoiceRow};
use super::{ChannelList, FlatRow};
use crate::call::members::{VoiceMember, VoiceMembers};
use crate::call::{CallState, SpeakingState, VoiceCall};
use crate::members::profile_trigger::{ProfileHandler, emit_from};
use fluxer_model::{Channel, ChannelId, ChannelKind, ChannelTree};

pub(super) type LiveRows = HashMap<SharedString, Entity<LiveVoiceMemberRow>>;

pub(super) struct RowBuilder {
    pub rows: Vec<FlatRow>,
    pub live: LiveRows,
    known: LiveRows,
    voice: Entity<VoiceMembers>,
    call: Option<Entity<VoiceCall>>,
    selected: Option<ChannelId>,
    on_profile: ProfileHandler,
}

struct Joined {
    connection: Option<String>,
    speaking: Entity<SpeakingState>,
    streams: HashSet<String>,
}

impl RowBuilder {
    pub(super) fn new(
        known: LiveRows,
        voice: Entity<VoiceMembers>,
        call: Option<Entity<VoiceCall>>,
        selected: Option<ChannelId>,
        cx: &Context<ChannelList>,
    ) -> Self {
        Self {
            rows: Vec::new(),
            live: LiveRows::new(),
            known,
            voice,
            call,
            selected,
            on_profile: emit_from(cx.weak_entity()),
        }
    }

    pub(super) fn tree(
        &mut self,
        tree: &ChannelTree,
        collapsed: &HashSet<ChannelId>,
        cx: &mut Context<ChannelList>,
    ) {
        for channel in &tree.uncategorized {
            self.channel(channel, cx);
        }
        for category in &tree.categories {
            let folded = collapsed.contains(&category.channel.id);
            self.rows.push(FlatRow::category(&category.channel, folded));
            for channel in &category.channels {
                if !folded || self.selected == Some(channel.id) {
                    self.channel(channel, cx);
                }
            }
        }
    }

    fn channel(&mut self, channel: &Channel, cx: &mut Context<ChannelList>) {
        let selected = self.selected == Some(channel.id);
        self.rows.push(FlatRow::channel(channel, selected));
        if channel.kind != ChannelKind::Voice {
            return;
        }
        let voice = self.voice.read(cx);
        let call = self.call.as_ref().map(|call| call.read(cx));
        let (members, joined) = match call.filter(|call| *call.channel_id() == channel.id) {
            Some(call) => (voice.in_call(call).into_owned(), Some(Joined::new(call))),
            None => (voice.in_channel(&channel.id).to_vec(), None),
        };
        for member in members {
            let connection = member.connection_id.clone();
            let face = match &joined {
                Some(joined) => Face::Live(self.live_member(member, joined, cx)),
                None => Face::Plain(member),
            };
            let row = VoiceRow::new(channel.id, connection, face);
            self.rows.push(FlatRow::Voice(row));
        }
    }

    fn live_member(
        &mut self,
        member: VoiceMember,
        joined: &Joined,
        cx: &mut Context<ChannelList>,
    ) -> Entity<LiveVoiceMemberRow> {
        let connection = member.connection_id.clone();
        let is_other = joined.connection.as_deref() != Some(connection.as_ref());
        let streaming = member.streaming || joined.streams.contains(connection.as_ref());
        let row = match self.known.remove(&connection) {
            Some(row) => {
                row.update(cx, |row, cx| row.sync(member, streaming, is_other, cx));
                row
            }
            None => cx.new(|cx| {
                LiveVoiceMemberRow::new(
                    member,
                    self.on_profile.clone(),
                    streaming,
                    is_other,
                    &joined.speaking,
                    cx,
                )
            }),
        };
        self.live.insert(connection, row.clone());
        row
    }
}

impl Joined {
    fn new(call: &VoiceCall) -> Self {
        let mut streams = HashSet::new();
        if let CallState::Live(live) = call.state() {
            streams.extend(live.streams().iter().map(|it| it.connection_id.clone()));
        }
        streams.extend(call.live_share().map(str::to_owned));
        Self {
            connection: call.connection_id().map(str::to_owned),
            speaking: call.speaking_state().clone(),
            streams,
        }
    }
}
