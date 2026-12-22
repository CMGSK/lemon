use std::rc::Rc;
use std::time::Duration;

use gpui_kit::*;

use super::{MainView, Pane};
use crate::call::lobby::{LobbyChannel, VoiceLobby};
use crate::call::view::VoiceView;
use crate::call::{CallEvent, VoiceCall};
use crate::runtime::spawn_cancellable;
use crate::stream::pip::{ExpandPip, StreamPip};
use fluxer_model::{ChannelId, GuildId};

pub(super) struct Call {
    _refresh_limits: Option<Task<()>>,
    pub(super) guild: GuildId,
    pub(super) channel_bitrate: Option<i64>,
    pub(super) call: Entity<VoiceCall>,
    pub(super) view: Entity<VoiceView>,
    pub(super) pip: Entity<StreamPip>,
    _moved: Option<Task<()>>,
    _left: Subscription,
    _expand_pip: Subscription,
}

impl MainView {
    pub(super) fn join(
        &mut self,
        channel: LobbyChannel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Two views of the joined channel would disconnect each other.
        let joined = self
            .call
            .as_ref()
            .is_some_and(|call| call.call.read(cx).channel_id() == &channel.id);
        if !joined {
            let Some(guild) = self.guild.as_ref().map(|guild| guild.id) else {
                return;
            };
            let (gateway, session) = (&self.gateway, self.session.clone());
            let LobbyChannel { id, name, bitrate } = channel;
            let limits = self.limits.for_call(&guild, bitrate);
            let call = cx.new(|cx| VoiceCall::new(gateway, session, guild, id, name, limits, cx));
            let voice = self.voice.clone();
            let view = cx.new(|cx| VoiceView::new(call.clone(), voice.clone(), window, cx));
            let pip = cx.new(|cx| StreamPip::new(call.clone(), voice, cx));
            let expand_pip = cx.subscribe(&pip, |this, _, _: &ExpandPip, cx| this.show_call(cx));
            let left = cx.subscribe(&call, |this, _, CallEvent::Left, cx| this.leave(cx));
            // Join first, so the old call's leave no longer matches and is ignored.
            let call = Call {
                _refresh_limits: self
                    .session
                    .self_hosted()
                    .then(|| self.watch_instance_limits(cx)),
                guild,
                channel_bitrate: bitrate,
                call,
                view,
                pip,
                _moved: None,
                _left: left,
                _expand_pip: expand_pip,
            };
            self.replace_call(Some(call), cx);
        }
        self.show_call(cx);
    }

    pub(super) fn show_call(&mut self, cx: &mut Context<Self>) {
        let Some(call_channel) = self
            .call
            .as_ref()
            .map(|call| *call.call.read(cx).channel_id())
        else {
            return;
        };
        self.opening_dm = None;
        if self.members_open && self.shown_chat().is_some() {
            self.hide_members(cx);
        }
        self.set_pane(Some(Pane::Voice), cx);
        self.channels.update(cx, |channels, cx| {
            channels.set_selected(self.guild.as_ref().map(|_| call_channel), cx)
        });
        cx.notify();
    }

    pub(super) fn leave(&mut self, cx: &mut Context<Self>) {
        let left = self
            .call
            .as_ref()
            .filter(|_| matches!(self.pane, Some(Pane::Voice)))
            .map(|call| {
                let voice = call.call.read(cx);
                LobbyChannel {
                    id: *voice.channel_id(),
                    name: voice.name().clone(),
                    bitrate: call.channel_bitrate,
                }
            });
        self.replace_call(None, cx);
        if let Some(channel) = left {
            let (voice, this) = (self.voice.clone(), cx.weak_entity());
            let on_join = Rc::new(
                move |channel: &LobbyChannel, window: &mut Window, cx: &mut App| {
                    let channel = channel.clone();
                    this.update(cx, |this, cx| this.join(channel, window, cx))
                        .ok();
                },
            );
            let lobby = cx.new(|cx| VoiceLobby::new(channel, voice, on_join, cx));
            self.set_pane(Some(Pane::Lobby(lobby)), cx);
        }
        cx.notify();
    }

    pub(super) fn call_moved(&mut self, channel: ChannelId, cx: &mut Context<Self>) {
        let Some(call) = &mut self.call else {
            return;
        };
        call.call.update(cx, |call, cx| call.moved(channel, cx));
        if self.guild.is_some() && matches!(self.pane, Some(Pane::Voice)) {
            self.channels
                .update(cx, |channels, cx| channels.set_selected(Some(channel), cx));
        }
        let (session, guild) = (self.session.clone(), call.guild);
        call._moved = Some(cx.spawn(async move |this, cx| {
            let loaded = spawn_cancellable(async move { session.channels(&guild).await }).await;
            let Ok(Ok(tree)) = loaded else {
                return;
            };
            let Some(found) = tree.find(&channel) else {
                return;
            };
            let name = SharedString::from(found.name.clone().unwrap_or_default());
            let bitrate = found.bitrate;
            this.update(cx, |this, cx| {
                let Some(call) = &mut this.call else {
                    return;
                };
                call.channel_bitrate = bitrate;
                call.call.update(cx, |call, cx| call.rename(name, cx));
                this.refresh_call_limits(cx);
            })
            .ok();
        }));
    }

    fn replace_call(&mut self, call: Option<Call>, cx: &mut Context<Self>) {
        let entity = call.as_ref().map(|call| call.call.clone());
        let guild = self
            .guild
            .as_ref()
            .map(|guild| guild.name.clone())
            .unwrap_or_default();
        self.call = call;
        self.dock.update(cx, |dock, cx| {
            dock.set_call(entity.clone().map(|call| (call, guild)), cx)
        });
        self.channels
            .update(cx, |channels, cx| channels.set_call(entity, cx));
    }

    fn watch_instance_limits(&self, cx: &mut Context<Self>) -> Task<()> {
        let session = self.session.clone();
        cx.spawn(async move |this, cx| {
            loop {
                let session = session.clone();
                let result = spawn_cancellable(async move { session.refresh_limits().await }).await;
                if let Ok(Ok(limits)) = result
                    && this
                        .update(cx, |this, cx| {
                            this.limits.set_rules(limits);
                            this.refresh_call_limits(cx);
                        })
                        .is_err()
                {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_secs(300))
                    .await;
            }
        })
    }

    pub(super) fn refresh_call_limits(&self, cx: &mut Context<Self>) {
        if let Some(call) = &self.call {
            let limits = self.limits.for_call(&call.guild, call.channel_bitrate);
            call.call.update(cx, |call, cx| call.set_limits(limits, cx));
        }
    }

    pub(super) fn guild_features_changed(
        &mut self,
        guild: GuildId,
        features: Option<Vec<String>>,
        cx: &mut Context<Self>,
    ) {
        if let Some(features) = features {
            let in_call = self.call.as_ref().is_some_and(|call| call.guild == guild);
            self.limits.set_guild_features(guild, features);
            if in_call {
                self.refresh_call_limits(cx);
            }
        }
    }
}
