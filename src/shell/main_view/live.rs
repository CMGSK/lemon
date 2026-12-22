use gpui_kit::*;

use super::{MainView, Pane};
use crate::call::lobby::LobbyChannel;
use crate::channel_list::ChannelSelected;
use fluxer_client::{GatewayEvent, GuildVoiceStates, MessageEvent};
use fluxer_model::{Channel, ChannelChange, ChannelId, GuildId, RoleChange};

impl MainView {
    pub(super) fn catch_up(&mut self, cx: &mut Context<Self>) {
        self.servers.update(cx, |rail, cx| rail.catch_up(cx));
        self.lookahead.outdate_trees();
        if let Some(guild) = &self.guild {
            let (tree, _) = self.lookahead.tree(&guild.id);
            self.channels
                .update(cx, |channels, cx| channels.load_channels(tree, cx));
        }
        self.lookahead.forget_pages();
        if let Some(chat) = self.shown_chat().cloned() {
            let newest = self.lookahead.newest(chat.read(cx).channel_id());
            chat.update(cx, |chat, cx| chat.catch_up(newest, cx));
        }
    }

    fn guild_channels_changed(
        &mut self,
        guild: &GuildId,
        change: &ChannelChange,
        cx: &mut Context<Self>,
    ) {
        self.lookahead.guild_channels_changed(guild, change);
        self.channels.update(cx, |channels, cx| {
            channels.channels_changed(guild, change, cx);
        });
        match change {
            ChannelChange::Upserted(channels) => {
                for channel in channels {
                    self.channel_changed(channel, cx);
                }
            }
            ChannelChange::Removed(channel) => self.channel_removed(guild, channel, cx),
        }
    }

    fn guild_roles_changed(
        &mut self,
        guild: &GuildId,
        change: &RoleChange,
        cx: &mut Context<Self>,
    ) {
        let open = self.guild.as_ref().is_some_and(|open| open.id == *guild);
        let roles = if open {
            self.roles.as_ref()
        } else {
            self.guilds.get(guild).map(|kept| &kept.roles)
        };
        if let Some(roles) = roles {
            roles.update(cx, |roles, cx| roles.change(change, cx));
        } else if let Some(ready) = self.ready_roles.get_mut(guild) {
            change.apply(ready);
        }
    }

    pub(super) fn channel_changed(&mut self, channel: &Channel, cx: &mut Context<Self>) {
        let changed = ChannelSelected::from(channel);
        if let Some(chat) = self.known_chat(&changed.id, cx).cloned() {
            chat.update(cx, |chat, cx| chat.channel_changed(&changed, cx));
            cx.notify();
        }
        if let Some(Pane::Lobby(lobby)) = &self.pane
            && *lobby.read(cx).channel_id() == changed.id
        {
            let channel = LobbyChannel {
                id: changed.id,
                name: changed.name.clone(),
                bitrate: changed.bitrate,
            };
            lobby.update(cx, |lobby, cx| lobby.channel_changed(channel, cx));
        }
        if let Some(call) = &mut self.call
            && *call.call.read(cx).channel_id() == changed.id
        {
            call.channel_bitrate = changed.bitrate;
            call.call
                .update(cx, |call, cx| call.rename(changed.name, cx));
            self.refresh_call_limits(cx);
        }
    }

    fn channel_removed(&mut self, guild: &GuildId, channel: &ChannelId, cx: &mut Context<Self>) {
        if self.last_channels.get(guild) == Some(channel) {
            self.last_channels.remove(guild);
        }
        let shown = match &self.pane {
            Some(Pane::Chat(chat)) => chat.view.read(cx).channel_id() == channel,
            Some(Pane::Lobby(lobby)) => lobby.read(cx).channel_id() == channel,
            _ => false,
        };
        if shown {
            self.hide_members(cx);
            self.set_pane(None, cx);
            self.channels
                .update(cx, |channels, cx| channels.set_selected(None, cx));
            cx.notify();
        }
        self.chats.take(channel);
    }

    pub(super) fn apply_live(&mut self, event: GatewayEvent, cx: &mut Context<Self>) {
        match event {
            GatewayEvent::SessionStarted => self.catch_up(cx),
            GatewayEvent::UserTraits(user) => {
                if user.id == self.me.id
                    && let Some(traits) = user.traits
                {
                    self.limits.set_traits(traits);
                    self.refresh_call_limits(cx);
                }
            }
            GatewayEvent::GuildFeatures(guild) => {
                self.servers.update(cx, |rail, cx| rail.refresh(cx));
                self.guild_features_changed(guild.id, guild.features, cx);
            }
            GatewayEvent::GuildRemoved(guild) => {
                self.servers.update(cx, |rail, cx| rail.remove(&guild, cx));
            }
            GatewayEvent::GuildEmojis(update) => {
                if let Some(emotes) = &self.emotes
                    && emotes.read(cx).id == update.guild_id
                {
                    emotes.update(cx, |emotes, cx| emotes.replace_live(update.emojis, cx));
                }
            }
            GatewayEvent::Message(event) => {
                if let MessageEvent::Created(message) = &event {
                    self.channels.update(cx, |channels, cx| {
                        channels.dm_activity(&message.channel_id, &message.id, cx);
                    });
                }
                self.sends.update(cx, |sends, _| sends.apply_live(&event));
                let channel = *event.channel_id();
                self.lookahead.channel_changed(&channel);
                if let Some(chat) = self.known_chat(&channel, cx).cloned() {
                    chat.update(cx, |chat, cx| chat.apply_live(event, cx));
                }
            }
            GatewayEvent::SocialReady(ready) => {
                if let Some(snapshot) = ready.private_channels {
                    self.channels
                        .update(cx, |channels, cx| channels.sync_dms(snapshot, cx));
                }
                self.friends.update(cx, |friends, cx| {
                    if let Some(relationships) = ready.relationships {
                        friends.replace(relationships, ready.users, cx);
                    }
                    friends.replace_presences(ready.presences, cx);
                });
            }
            GatewayEvent::PrivateChannelChanged(channel) => {
                self.channels
                    .update(cx, |channels, cx| channels.upsert_dm(channel, cx));
            }
            GatewayEvent::PrivateChannelRemoved(id) => {
                self.channels
                    .update(cx, |channels, cx| channels.remove_dm(&id, cx));
            }
            GatewayEvent::GuildChannels(guild, change) => {
                self.guild_channels_changed(&guild, &change, cx);
            }
            GatewayEvent::GuildRoles(guild, change) => {
                self.guild_roles_changed(&guild, &change, cx);
            }
            GatewayEvent::GuildMember(guild, member) => {
                self.directory
                    .update(cx, |dir, cx| dir.ingest_member(&guild, &member, cx));
                if member.user.id == self.me.id {
                    self.sync_emote_menu(cx);
                }
            }
            GatewayEvent::RelationshipChanged(relationship) => {
                self.friends.update(cx, |friends, cx| {
                    friends.relationship_changed(relationship, cx);
                });
            }
            GatewayEvent::RelationshipRemoved(user) => self
                .friends
                .update(cx, |friends, cx| friends.relationship_removed(user, cx)),
            GatewayEvent::PresencesChanged(presences) => self
                .friends
                .update(cx, |friends, cx| friends.presences_changed(&presences, cx)),
            GatewayEvent::MembersChunk(chunk) => {
                let guild_id = chunk
                    .guild_id
                    .or_else(|| self.guild.as_ref().map(|guild| guild.id));
                if let Some(guild_id) = guild_id {
                    let members = chunk.into_members();
                    self.friends
                        .update(cx, |friends, cx| friends.member_presences(&members, cx));
                    self.directory
                        .update(cx, |dir, cx| dir.ingest_members(&guild_id, &members, cx));
                }
            }
            GatewayEvent::MemberList(update) => {
                self.friends.update(cx, |friends, cx| {
                    friends.member_presences(update.members(), cx);
                });
                self.directory
                    .update(cx, |dir, cx| dir.ingest_member_list(&update, cx));
                if let Some(members) = &self.members {
                    members
                        .view
                        .update(cx, |members, cx| members.apply_live(update, cx));
                }
            }
            GatewayEvent::GuildVoiceStates(guild) => self.guild_arrived(guild, cx),
            GatewayEvent::VoiceState(state) => {
                self.directory
                    .update(cx, |dir, cx| dir.ingest_voice_state(&state, cx));
                self.voice
                    .update(cx, |voice, cx| voice.apply(state, self.session.media(), cx));
            }
            GatewayEvent::VoiceMoved(Some(channel)) => self.call_moved(channel, cx),
            GatewayEvent::VoiceMoved(None) => {
                if self.call.is_some() {
                    self.leave(cx);
                }
            }
            GatewayEvent::VoiceServer(server) => {
                if let Some(call) = &self.call {
                    call.call.update(cx, |call, cx| call.connect(server, cx));
                }
            }
            GatewayEvent::VoiceRefused { code, message } => {
                if let Some(call) = &self.call {
                    call.call
                        .update(cx, |call, cx| call.refused(&code, &message, cx));
                }
            }
        }
    }

    fn guild_arrived(&mut self, guild: GuildVoiceStates, cx: &mut Context<Self>) {
        self.servers
            .update(cx, |rail, cx| rail.announce(guild.id, cx));
        if let Some(emotes) = &self.emotes
            && emotes.read(cx).id == guild.id
            && let Some(emojis) = guild.emojis
        {
            emotes.update(cx, |emotes, cx| emotes.replace_live(emojis, cx));
        }
        let owner_id = guild.properties.as_ref().and_then(|props| props.owner_id);
        self.directory.update(cx, |dir, cx| {
            dir.ingest_guild_snapshot(
                &guild.id,
                owner_id,
                guild.members,
                guild.presences,
                &guild.voice_states,
                cx,
            );
        });
        if !guild.roles.is_empty() {
            if self.guild.as_ref().is_some_and(|open| open.id == guild.id)
                && let Some(roles) = &self.roles
            {
                roles.update(cx, |roles, cx| roles.seed(guild.roles, cx));
            } else if let Some(kept) = self.guilds.get(&guild.id) {
                kept.roles
                    .update(cx, |roles, cx| roles.seed(guild.roles, cx));
            } else {
                self.ready_roles.insert(guild.id, guild.roles);
            }
        }
        self.voice.update(cx, |voice, cx| {
            voice.replace_guild(&guild.id, guild.voice_states, self.session.media(), cx);
        });
        if self.guild.as_ref().is_some_and(|open| open.id == guild.id) {
            cx.notify();
        }
        self.guild_features_changed(guild.id, guild.properties.and_then(|p| p.features), cx);
    }
}
