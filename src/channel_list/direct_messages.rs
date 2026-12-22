use gpui_kit::assets::IconName;
use gpui_kit::component::{WindowExt as _, notification::Notification};
use gpui_kit::*;

use super::channel_row::{ChannelRow, ROW_HOVER_GROUP};
use super::home::HomeSidebar;
use super::{ChannelList, ChannelSelected, FriendsSelected};
use crate::friends::Friends;
use crate::prefetch::Pointing;
use crate::runtime::spawn_mutation;
use crate::widgets::presence_avatar::PresenceAvatar;
use fluxer_client::Session;
use fluxer_model::{Channel, ChannelId, MessageId, UserId};
use lemon_components::button::IconButton;
use lemon_components::control::Tone;
use lemon_state::Presence;
use lemon_theme::tokens::{Radius, Tokens};

pub(crate) struct CloseDmRequested(pub(crate) ChannelId);

impl ChannelList {
    pub(crate) fn restore_dm(&mut self, dm: Option<ChannelId>) {
        self.restore_dm = dm.filter(|_| self.direct_messages.is_empty());
    }

    pub(crate) fn sync_dms(&mut self, snapshot: Vec<Channel>, cx: &mut Context<Self>) {
        self.direct_messages.replace(snapshot);
        if self.home {
            let last = self.restore_dm.take();
            if let Some(dm) = last.and_then(|dm| self.direct_message(&dm)) {
                self.select(dm, cx);
            }
            cx.notify();
        }
    }

    pub(crate) fn upsert_dm(&mut self, channel: Channel, cx: &mut Context<Self>) {
        if self.direct_messages.upsert(channel) && self.home {
            cx.notify();
        }
    }

    pub(crate) fn close_dm(
        &mut self,
        request: &CloseDmRequested,
        session: Session,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let id = &request.0;
        if !self.direct_messages.contains(id) || self.closing_dms.contains_key(id) {
            return;
        }
        let (channel, closing) = (*id, *id);
        let task = spawn_mutation(
            window,
            cx,
            async move { session.close_direct_message(&channel).await },
            move |this, result, window, cx| match result {
                Ok(()) => this.remove_dm(&closing, cx),
                Err(error) => {
                    this.closing_dms.remove(&closing);
                    window.push_notification(
                        Notification::error(format!("Couldn't close direct message: {error}")),
                        cx,
                    );
                    cx.notify();
                }
            },
        );
        self.closing_dms.insert(*id, task);
        cx.notify();
    }

    pub(crate) fn remove_dm(&mut self, id: &ChannelId, cx: &mut Context<Self>) {
        self.closing_dms.remove(id);
        if self.direct_messages.remove(id) && self.home {
            if self.selected_dm.as_ref() == Some(id) {
                self.set_selected(None, cx);
                cx.emit(FriendsSelected);
            }
            cx.notify();
        }
    }

    pub(crate) fn direct_message(&self, id: &ChannelId) -> Option<ChannelSelected> {
        self.direct_messages.get(id).map(ChannelSelected::from)
    }

    pub(crate) fn direct_message_with(&self, user: &UserId) -> Option<ChannelSelected> {
        self.direct_messages.with(user).map(ChannelSelected::from)
    }

    pub(crate) fn dm_activity(
        &mut self,
        id: &ChannelId,
        message: &MessageId,
        cx: &mut Context<Self>,
    ) {
        if self.direct_messages.message(id, *message) && self.home {
            cx.notify();
        }
    }

    pub(crate) fn refresh_presences(&self, cx: &mut Context<Self>) {
        if self.home && !self.direct_messages.is_empty() {
            cx.notify();
        }
    }

    pub(super) fn render_home(&self, cx: &Context<Self>) -> HomeSidebar {
        let friends = Friends::shared(cx);
        let ring = Tokens::get(cx).sheet;
        let rows = self
            .direct_messages
            .recent()
            .into_iter()
            .filter_map(|channel| {
                let recipient = channel.dm_recipient()?;
                let selection = ChannelSelected::from(channel);
                let id = SharedString::from(channel.id.to_string());
                let at = selection.id;
                let closing = self.closing_dms.contains_key(&channel.id);
                let close = channel.id;
                let presence = friends
                    .as_ref()
                    .and_then(|friends| friends.read(cx).presence(&recipient.id))
                    .unwrap_or(Presence::Offline);
                let avatar = PresenceAvatar::new(
                    selection.name.clone(),
                    self.media
                        .avatar(recipient)
                        .map(crate::widgets::avatar_source),
                    presence,
                    px(28.),
                    ring,
                );
                let button = IconButton::new("close-dm", IconName::X, "Close direct message")
                    .small()
                    .tone(Tone::Danger)
                    .reveal_with(ROW_HOVER_GROUP)
                    .disabled(closing)
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(CloseDmRequested(close))));
                Some(
                    ChannelRow::new(id, selection.kind, selection.name.clone())
                        .leading(avatar)
                        .trailing(button)
                        .selected(
                            (self.selected_dm.as_ref() == Some(&channel.id))
                                .then(|| self.glide.clone()),
                        )
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.select(selection.clone(), cx)),
                        )
                        .on_hover(cx.listener(move |_, entered: &bool, _, cx| {
                            cx.emit(Pointing {
                                at,
                                entered: *entered,
                            });
                        }))
                        .into_any_element(),
                )
            });
        HomeSidebar {
            friends: self.selected_dm.is_none(),
            empty: self.direct_messages.is_empty(),
            conversations: self
                .glide
                .clone()
                .track(
                    div(),
                    "home-glide",
                    self.selected_dm,
                    Tokens::get(cx).radius(Radius::Control),
                    cx,
                    rows,
                )
                .into_any_element(),
            on_friends: Box::new(cx.listener(|_, _, _, cx| cx.emit(FriendsSelected))),
        }
    }
}
