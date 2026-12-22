use gpui_kit::component::{WindowExt as _, notification::Notification};
use gpui_kit::*;

use super::{ActiveMainView, KeptGuild, MainView, OpenChat, Pane};
use crate::call::lobby::LobbyChannel;
use crate::channel_list::ChannelSelected;
use crate::chat::{ChannelView, LemonWish, MentionContext, Typed};
use crate::context_menu::CurrentUser;
use crate::emoji::server_emotes::GuildEmotes;
use crate::friends::{Friends, FriendsPane};
use crate::members::guild_roles::{ChannelPermissions, GuildRoles};
use crate::runtime::spawn_request;
use crate::settings::{AppSettings, LastChat, LastDm};
use crate::shell::guild_rail::GuildSelected;
use fluxer_model::{ChannelId, ChannelKind, RelationshipKind, UserId};

impl MainView {
    pub(super) fn select_guild(
        &mut self,
        guild: &GuildSelected,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.opening_dm = None;
        self.gateway.focus_guild(guild.id);
        self.limits.know_guild_features(&guild.id, &guild.features);
        self.set_pane(None, cx);
        self.hide_members(cx);
        if let (Some(left), Some(roles)) = (self.guild.take(), self.roles.take()) {
            let members = self.members.take();
            self.guilds.keep(left.id, KeptGuild { roles, members });
        }
        let kept = self.guilds.take(&guild.id);
        let roles = match &kept {
            Some(kept) => kept.roles.clone(),
            None => {
                let seeded = self.ready_roles.remove(&guild.id);
                cx.new(|cx| {
                    let mut roles = GuildRoles::new(self.session.clone(), guild.id);
                    if let Some(seeded) = seeded {
                        roles.seed(seeded, cx);
                    }
                    roles
                })
            }
        };
        let members = match kept.and_then(|kept| kept.members) {
            Some(members) => members,
            None => self.guild_members(&guild.id, roles.clone(), window, cx),
        };
        let member_view = members.view.clone();
        self.members = Some(members);
        self.member_drawer.update(cx, |drawer, cx| {
            drawer.set_view(Some(member_view), cx);
            drawer.set_open(false, true, cx);
        });
        self.emoji_permissions_changed =
            Some(cx.observe(&roles, |this, _, cx| this.sync_emote_menu(cx)));
        self.roles = Some(roles);
        self.guild = Some(guild.clone());
        self.sync_emote_menu(cx);
        self.emotes =
            Some(cx.new(|cx| GuildEmotes::new(guild.id, self.session.clone(), window, cx)));
        let restore = self.last_channels.get(&guild.id).copied();
        let (tree, stale) = self.lookahead.tree(&guild.id);
        self.channels.update(cx, |channels, cx| {
            channels.show_guild(guild, tree, stale, restore, cx);
        });
        cx.notify();
    }

    pub(super) fn open_guild_changed(&mut self, guild: &GuildSelected, cx: &mut Context<Self>) {
        self.guild = Some(guild.clone());
        self.channels
            .update(cx, |channels, cx| channels.guild_changed(guild, cx));
        self.sync_emote_menu(cx);
        cx.notify();
    }

    pub(super) fn show_home(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let last = self.last_dm(cx);
        if let Some(dm) = last.and_then(|dm| self.channels.read(cx).direct_message(&dm)) {
            self.open(&dm, window, cx);
            return;
        }
        self.enter_home(None, cx);
        self.show_friends(window, cx);
        self.channels
            .update(cx, |channels, _| channels.restore_dm(last));
    }

    fn last_dm(&self, cx: &App) -> Option<ChannelId> {
        AppSettings::get(cx)
            .last_dm
            .as_ref()
            .filter(|last| last.instance == self.session.instance() && last.user_id == self.me.id)
            .map(|last| last.channel_id)
    }

    pub(super) fn remember_dm(&self, dm: Option<ChannelId>, cx: &mut App) {
        if self.last_dm(cx) == dm {
            return;
        }
        let last = dm.map(|channel_id| LastDm {
            instance: self.session.instance().to_owned(),
            user_id: self.me.id,
            channel_id,
        });
        AppSettings::update(cx, |settings| settings.last_dm = last);
    }

    fn enter_home(&mut self, dm: Option<ChannelId>, cx: &mut Context<Self>) {
        self.servers.update(cx, |rail, cx| rail.mark_home(cx));
        self.emotes = None;
        self.emoji_permissions_changed = None;
        self.hide_members(cx);
        if let (Some(left), Some(roles)) = (self.guild.take(), self.roles.take()) {
            let members = self.members.take();
            self.guilds.keep(left.id, KeptGuild { roles, members });
        }
        self.member_drawer.update(cx, |drawer, cx| {
            drawer.set_view(None, cx);
            drawer.set_open(false, true, cx);
        });
        self.channels.update(cx, |channels, cx| {
            channels.show_home(cx);
            channels.set_selected(dm, cx);
        });
    }

    pub(super) fn show_friends(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.opening_dm = None;
        self.channels
            .update(cx, |channels, cx| channels.set_selected(None, cx));
        self.friends
            .update(cx, |friends, cx| friends.load(window, cx));
        if self.friends_pane.is_none() {
            let friends = self.friends.clone();
            let pane = cx.new(|cx| FriendsPane::new(friends, window, cx));
            let profile = cx.subscribe_in(&pane, window, Self::open_profile);
            self.friends_pane = Some((pane, profile));
        }
        self.set_pane(Some(Pane::Friends), cx);
        cx.notify();
    }

    pub(crate) fn message_action(user: &UserId, cx: &App) -> Option<crate::widgets::ClickHandler> {
        let view = cx.try_global::<ActiveMainView>()?.0.clone();
        let friends = Friends::shared(cx)?;
        if CurrentUser::is_me(user, cx)
            || friends.read(cx).kind(user) == Some(RelationshipKind::Other)
        {
            return None;
        }
        let user = *user;
        Some(Box::new(move |_, window, cx| {
            view.update(cx, |this, cx| this.open_dm(&user, window, cx))
                .ok();
        }))
    }

    fn open_dm(&mut self, user: &UserId, window: &mut Window, cx: &mut Context<Self>) {
        if self.friends.read(cx).kind(user) == Some(RelationshipKind::Other) {
            return;
        }
        if self
            .active_profile
            .as_ref()
            .is_some_and(|(_, id, _)| id == user)
        {
            self.close_overlay(window, cx);
        }
        if let Some(channel) = self.channels.read(cx).direct_message_with(user) {
            self.open(&channel, window, cx);
            return;
        }
        if self
            .opening_dm
            .as_ref()
            .is_some_and(|(pending, _)| pending == user)
        {
            return;
        }
        self.channels
            .update(cx, |channels, _| channels.restore_dm(None));
        let (session, recipient) = (self.session.clone(), *user);
        let task = spawn_request(
            window,
            cx,
            async move { session.open_direct_message(&recipient).await },
            |this, result, window, cx| {
                this.opening_dm = None;
                let failure = match result {
                    Ok(channel) if channel.dm_recipient().is_some() => {
                        let selection = ChannelSelected::from(&channel);
                        this.channels
                            .update(cx, |channels, cx| channels.upsert_dm(channel, cx));
                        this.open(&selection, window, cx);
                        return;
                    }
                    Ok(_) => "The server returned a direct message without a recipient.".into(),
                    Err(error) => format!("Couldn't open direct message: {error}"),
                };
                window.push_notification(Notification::error(failure), cx);
            },
        );
        self.opening_dm = Some((*user, task));
    }

    pub(super) fn set_pane(&mut self, pane: Option<Pane>, cx: &mut Context<Self>) {
        let was_voice = matches!(self.pane, Some(Pane::Voice));
        let now_voice = matches!(pane, Some(Pane::Voice));
        let now_chat = matches!(pane, Some(Pane::Chat(_)));
        if let Some(Pane::Chat(chat)) = std::mem::replace(&mut self.pane, pane) {
            let id = *chat.view.read(cx).channel_id();
            self.chats.keep(id, chat);
            self.chats
                .retain_recent(2, |chat| chat.view.read(cx).has_draft(cx));
        }
        if let Some(call) = &self.call {
            if now_voice && !was_voice {
                let video = call.pip.update(cx, |pip, cx| pip.deactivate(cx));
                call.view.update(cx, |view, cx| view.give_video(video, cx));
            } else if !now_voice && was_voice {
                let video = call.view.update(cx, |view, _| view.take_video());
                call.pip.update(cx, |pip, cx| pip.activate(video, cx));
            }
        }
        let open_drawer = now_chat && self.members_open && self.members.is_some();
        self.member_drawer
            .update(cx, |drawer, cx| drawer.set_open(open_drawer, true, cx));
    }

    pub(super) fn shown_chat(&self) -> Option<&Entity<ChannelView>> {
        match &self.pane {
            Some(Pane::Chat(chat)) => Some(&chat.view),
            _ => None,
        }
    }

    pub(super) fn known_chat(&self, channel: &ChannelId, cx: &App) -> Option<&Entity<ChannelView>> {
        self.shown_chat()
            .filter(|chat| chat.read(cx).channel_id() == channel)
            .or_else(|| self.chats.get(channel).map(|chat| &chat.view))
    }

    fn open_chat(
        &mut self,
        channel: &ChannelSelected,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> OpenChat {
        let newest = self.lookahead.newest(&channel.id);
        if let Some(chat) = self.chats.take(&channel.id) {
            chat.view.update(cx, |chat, cx| {
                chat.channel_changed(channel, cx);
                chat.set_emotes(self.emotes.clone(), cx);
                chat.catch_up(newest, cx);
            });
            return chat;
        }
        let (sends, me) = (self.sends.clone(), self.me.clone());
        let limits = self
            .limits
            .attachments(self.guild.as_ref().map(|guild| &guild.id));
        let mentions = self
            .guild
            .as_ref()
            .zip(self.roles.clone())
            .map(|(guild, roles)| MentionContext {
                permissions: ChannelPermissions {
                    guild: guild.id,
                    me: self.me.id,
                    owner_id: guild.owner_id,
                    guild_permissions: guild.permissions,
                    overwrites: channel.overwrites.clone(),
                    roles,
                    directory: self.directory.clone(),
                },
                search: self.gateway.member_search(guild.id),
            });
        let view = cx.new(|cx| {
            let mut view = ChannelView::new(sends, me, channel, limits, newest, window, cx);
            view.set_emotes(self.emotes.clone(), cx);
            match mentions {
                Some(mentions) => view.in_guild(mentions, cx),
                None => view,
            }
        });
        let subscriptions = [
            cx.subscribe_in(&view, window, Self::open_image_preview),
            cx.subscribe_in(&view, window, Self::open_profile),
            cx.subscribe_in(&view, window, Self::open_reaction_picker),
            cx.subscribe_in(&view, window, Self::confirm_delete),
            cx.subscribe(&view, |this, _, _: &Typed, cx| this.drop_lemon(cx)),
            cx.subscribe_in(&view, window, |this, _, wish: &LemonWish, window, cx| {
                this.pour(wish, window, cx);
            }),
        ];
        OpenChat {
            view,
            _subscriptions: subscriptions,
        }
    }

    pub(super) fn open(
        &mut self,
        channel: &ChannelSelected,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.opening_dm = None;
        if channel.kind == ChannelKind::DirectMessage {
            self.remember_dm(Some(channel.id), cx);
            self.enter_home(Some(channel.id), cx);
        }
        if channel.kind != ChannelKind::Voice {
            let shown = self
                .shown_chat()
                .is_some_and(|chat| chat.read(cx).channel_id() == &channel.id);
            if !shown {
                let chat = self.open_chat(channel, window, cx);
                self.set_pane(Some(Pane::Chat(chat)), cx);
            }
            if let Some(guild) = &self.guild {
                self.last_channels.insert(guild.id, channel.id);
                let current = LastChat {
                    instance: self.session.instance().to_owned(),
                    user_id: self.me.id,
                    guild_id: guild.id,
                    channel_id: channel.id,
                };
                if AppSettings::get(cx).last_chat.as_ref() != Some(&current) {
                    AppSettings::update(cx, |settings| settings.last_chat = Some(current));
                }
            }
            if self.members_open {
                self.show_members(cx);
            }
            cx.notify();
            return;
        }
        let channel = LobbyChannel {
            id: channel.id,
            name: channel.name.clone(),
            bitrate: channel.bitrate,
        };
        self.join(channel, window, cx);
    }
}
