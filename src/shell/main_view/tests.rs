use gpui_kit::{App, Context, Entity, FocusHandle, Window};

use super::MainView;
use crate::call::VoiceCall;
use crate::call::lobby::LobbyChannel;
use crate::channel_list::{ChannelSelected, FriendsSelected};
use crate::chat::ChannelView;
use crate::prefetch::remembered::Remembered;
use crate::shell::guild_rail::GuildRail;
use fluxer_client::GatewayEvent;
use fluxer_model::RoleId;

impl MainView {
    pub(crate) fn select_channel_for_test(&self, channel: ChannelSelected, cx: &mut Context<Self>) {
        self.channels.update(cx, |_, cx| cx.emit(channel));
    }

    pub(crate) fn apply_live_for_test(&mut self, event: GatewayEvent, cx: &mut Context<Self>) {
        self.apply_live(event, cx);
    }

    pub(crate) fn select_friends_for_test(&self, cx: &mut Context<Self>) {
        self.channels.update(cx, |_, cx| cx.emit(FriendsSelected));
    }

    pub(crate) fn active_chat_for_test(&self) -> Option<&Entity<ChannelView>> {
        self.shown_chat()
    }

    pub(crate) fn servers_for_test(&self) -> &Entity<GuildRail> {
        &self.servers
    }

    pub(crate) fn open_guild_for_test(&self) -> Option<&str> {
        self.guild.as_ref().map(|guild| guild.name.as_ref())
    }

    pub(crate) fn emoji_settings_shown_for_test(&self, cx: &App) -> bool {
        self.channels.read(cx).emoji_settings_shown_for_test()
    }

    pub(crate) fn open_role_for_test(&self, role: RoleId, cx: &App) -> Option<String> {
        let roles = self.roles.as_ref()?.read(cx).roles();
        roles.get(role).map(|role| role.name.clone())
    }

    pub(crate) fn overlays_for_test(&self) -> (bool, bool) {
        (self.overlay.is_some(), self.leaving.view().is_some())
    }

    pub(crate) fn close_overlay_for_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_overlay(window, cx);
    }

    pub(crate) fn composer_focus_for_test(&self, cx: &App) -> FocusHandle {
        self.shown_chat()
            .unwrap()
            .read(cx)
            .composer_focus_for_test(cx)
    }

    pub(crate) fn join_for_test(
        &mut self,
        channel: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<VoiceCall> {
        let channel = LobbyChannel {
            id: channel.parse().unwrap(),
            name: "voice".into(),
            bitrate: None,
        };
        self.join(channel, window, cx);
        self.call.as_ref().unwrap().call.clone()
    }

    pub(crate) fn evict_cached_chats_for_test(&mut self) {
        self.chats = Remembered::new(super::KEPT_CHATS);
    }
}
