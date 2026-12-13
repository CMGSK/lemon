use futures::StreamExt as _;
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _, StyledExt as _,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use gpui_kit::*;
use std::time::Duration;

use crate::api::{
    AccountLimits, Authenticated, ChannelId, ChannelKind, Gateway, GatewayEvent, GuildId, Session,
};
use crate::components::channel_list::{
    ChannelList, ChannelSelected, FriendsSelected, SettingsRequested,
};
use crate::components::chat::{Author, ChannelView, ImagePreview, SendQueue, Stage, Theater};
use crate::components::context_menu::UserMenu;
use crate::components::emoji_text::EmojiText;
use crate::components::friends::FriendsView;
use crate::components::guild_rail::{GuildRail, GuildSelected, HomeSelected};
use crate::components::image_preview_overlay::ImagePreviewOverlay;
use crate::components::member_list::{MemberListView, MemberRangesChanged};
use crate::components::modal_overlay::OverlayCloseRequested;
use crate::components::profile_card::ProfileCard;
use crate::components::profile_trigger::ProfileRequested;
use crate::components::settings_overlay::SettingsOverlay;
use crate::components::sign_out_button::SignOutButton;
use crate::components::video_overlay::VideoOverlay;
use crate::components::voice_members::VoiceMembers;
use crate::components::voice_view::VoiceView;
use crate::emoji;
use crate::guild_roles::GuildRoles;
use crate::image_lru::ImageLru;
use crate::voice::{CallEvent, VoiceCall};

pub struct MainView {
    session: Session,
    sends: Entity<SendQueue>,
    me: Author,
    limits: AccountLimits,
    gateway: Gateway,
    servers: Entity<GuildRail>,
    channels: Entity<ChannelList>,
    friends: Entity<FriendsView>,
    user_menu: UserMenu,
    voice: Entity<VoiceMembers>,
    guild: Option<GuildSelected>,
    roles: Option<Entity<GuildRoles>>,
    pane: Option<Pane>,
    members: Option<GuildMembers>,
    members_open: bool,
    overlay: Option<OpenOverlay>,
    /// The clip shown fullscreen, in the overlay.
    screening: Option<Screening>,
    sign_out: Entity<SignOutButton>,
    /// Outlives switching to a chat or another guild. Dropping it leaves.
    call: Option<Call>,
    images: Entity<ImageLru>,
    _live: Task<()>,
    _subscriptions: [Subscription; 8],
}

enum Pane {
    Friends,
    Chat {
        view: Entity<ChannelView>,
        _subscriptions: [Subscription; 2],
    },
    /// Shows the call.
    Voice,
}

struct OpenOverlay {
    view: AnyView,
    focus: FocusHandle,
    previous_focus: Option<FocusHandle>,
    _closed: Subscription,
}

struct Screening {
    stage: Stage,
    /// Whether showing it made the window fullscreen, to undo on leaving.
    made_fullscreen: bool,
}

struct Call {
    _refresh_limits: Option<Task<()>>,
    guild: GuildId,
    channel_bitrate: Option<i64>,
    call: Entity<VoiceCall>,
    view: Entity<VoiceView>,
    /// Loads the name and bitrate of the channel a moderator moved us to.
    _moved: Option<Task<()>>,
    _events: Subscription,
}

struct GuildMembers {
    view: Entity<MemberListView>,
    _subscriptions: [Subscription; 2],
}

impl MainView {
    pub fn new(
        auth: &Authenticated,
        sign_out: Entity<SignOutButton>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        emoji::set_cdn(auth.session.static_cdn(), cx);
        let me = Author::new(&auth.user, auth.session.media());
        let servers = cx.new(|cx| GuildRail::new(auth.session.clone(), window, cx));
        let voice = cx.new(|_| VoiceMembers::new(me.clone()));
        let friends = cx.new(|cx| FriendsView::new(auth.session.clone(), window, cx));
        let user_menu = UserMenu::new(me.id.clone(), friends.downgrade());
        let channels = cx.new(|cx| {
            ChannelList::new(
                auth.session.clone(),
                me.clone(),
                voice.clone(),
                user_menu.clone(),
                cx,
            )
        });
        let subscriptions = [
            cx.subscribe_in(
                &servers,
                window,
                |this, _, guild: &GuildSelected, window, cx| {
                    this.gateway.focus_guild(guild.id.clone());
                    this.guild = Some(guild.clone());
                    this.limits.know_guild_features(&guild.id, &guild.features);
                    this.pane = None;
                    let roles = cx.new(|_| GuildRoles::new(this.session.clone(), guild.id.clone()));
                    this.members = Some(this.guild_members(&guild.id, roles.clone(), window, cx));
                    this.roles = Some(roles);
                    this.channels
                        .update(cx, |channels, cx| channels.show_guild(guild, window, cx));
                    cx.notify();
                },
            ),
            cx.subscribe_in(
                &channels,
                window,
                |this, _, channel: &ChannelSelected, window, cx| this.open(channel, window, cx),
            ),
            cx.subscribe_in(
                &channels,
                window,
                |this, _, _: &SettingsRequested, window, cx| this.open_settings(window, cx),
            ),
            cx.subscribe_in(&channels, window, Self::open_profile),
            cx.subscribe_in(&servers, window, |this, _, _: &HomeSelected, window, cx| {
                this.show_home(window, cx);
            }),
            cx.subscribe_in(
                &channels,
                window,
                |this, _, _: &FriendsSelected, window, cx| {
                    this.show_friends(window, cx);
                },
            ),
            cx.subscribe_in(&friends, window, Self::open_profile),
            cx.observe_global_in::<Theater>(window, |this, window, cx| {
                this.theater_changed(window, cx)
            }),
        ];

        let (gateway, mut events) = Gateway::connect(&auth.session);
        let live = cx.spawn(async move |this, cx| {
            while let Some(event) = events.next().await {
                if this
                    .update(cx, |this, cx| this.apply_live(event, cx))
                    .is_err()
                {
                    break;
                }
            }
        });

        Self {
            session: auth.session.clone(),
            sends: cx.new(|_| SendQueue::new(auth.session.clone(), me.id.clone())),
            limits: AccountLimits::new(auth.session.discovered_limits(), auth.user.traits.clone()),
            me,
            gateway,
            servers,
            channels,
            friends,
            user_menu,
            voice,
            guild: None,
            roles: None,
            pane: None,
            members: None,
            members_open: true,
            overlay: None,
            screening: None,
            sign_out,
            call: None,
            images: ImageLru::new(cx),
            _live: live,
            _subscriptions: subscriptions,
        }
    }

    fn show_home(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.hide_members(cx);
        self.guild = None;
        self.roles = None;
        self.members = None;
        self.channels
            .update(cx, |channels, cx| channels.show_home(cx));
        self.show_friends(window, cx);
    }

    fn show_friends(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.friends
            .update(cx, |friends, cx| friends.load(window, cx));
        if let Some(call) = &self.call {
            call.view.update(cx, |view, _| view.hide_stream());
        }
        self.pane = Some(Pane::Friends);
        cx.notify();
    }

    fn open(&mut self, channel: &ChannelSelected, window: &mut Window, cx: &mut Context<Self>) {
        if channel.kind != ChannelKind::Voice {
            let (sends, me, images) = (self.sends.clone(), self.me.clone(), self.images.clone());
            let limits = self
                .limits
                .attachments(self.guild.as_ref().map(|guild| &guild.id));
            let guild = self
                .guild
                .as_ref()
                .zip(self.roles.clone())
                .map(|(guild, roles)| (roles, self.gateway.member_search(guild.id.clone())));
            let view = cx.new(|cx| {
                let view = ChannelView::new(
                    sends,
                    me,
                    channel,
                    images,
                    limits,
                    self.user_menu.clone(),
                    window,
                    cx,
                );
                match guild {
                    Some((roles, search)) => view.in_guild(roles, search, cx),
                    None => view,
                }
            });
            let subscriptions = [
                cx.subscribe_in(&view, window, Self::open_image_preview),
                cx.subscribe_in(&view, window, Self::open_profile),
            ];
            self.pane = Some(Pane::Chat {
                view,
                _subscriptions: subscriptions,
            });
            if let Some(call) = &self.call {
                // The stream draws above the window, so it cannot stay behind the chat.
                call.view.update(cx, |view, _| view.hide_stream());
            }
            if self.members_open {
                self.show_members(cx);
            }
            cx.notify();
            return;
        }
        // A second view of the joined channel would rejoin it, and the old
        // view's leave, sent on release, would then disconnect both.
        let joined = self
            .call
            .as_ref()
            .is_some_and(|call| call.call.read(cx).channel_id() == &channel.id);
        if !joined {
            let Some(guild) = self.guild.as_ref().map(|guild| guild.id.clone()) else {
                return;
            };
            let (gateway, session) = (&self.gateway, self.session.clone());
            let (id, name) = (channel.id.clone(), channel.name.clone());
            let limits = self.limits.for_call(&guild, channel.bitrate);
            let call =
                cx.new(|cx| VoiceCall::new(gateway, session, guild.clone(), id, name, limits, cx));
            let voice = self.voice.clone();
            let view = cx
                .new(|cx| VoiceView::new(call.clone(), voice, self.user_menu.clone(), window, cx));
            let events = cx.subscribe(&call, |this, _, CallEvent::Left, cx| this.leave(cx));
            // Joining moves the gateway's voice state first, so the old
            // call's leave no longer matches and is ignored.
            let call = Call {
                _refresh_limits: self
                    .session
                    .self_hosted()
                    .then(|| self.watch_instance_limits(cx)),
                guild,
                channel_bitrate: channel.bitrate,
                call,
                view,
                _moved: None,
                _events: events,
            };
            self.replace_call(Some(call), cx);
        }
        if self.members_open && matches!(self.pane, Some(Pane::Chat { .. })) {
            self.hide_members(cx);
        }
        self.pane = Some(Pane::Voice);
        cx.notify();
    }

    fn leave(&mut self, cx: &mut Context<Self>) {
        self.replace_call(None, cx);
        if matches!(self.pane, Some(Pane::Voice)) {
            self.pane = None;
        }
        cx.notify();
    }

    /// The call reconnects once the new channel's voice server answers, and
    /// takes its name and bitrate once they load.
    fn call_moved(&mut self, channel: ChannelId, cx: &mut Context<Self>) {
        let Some(call) = &mut self.call else {
            return;
        };
        call.call
            .update(cx, |call, cx| call.moved(channel.clone(), cx));
        let (session, guild) = (self.session.clone(), call.guild.clone());
        call._moved = Some(cx.spawn(async move |this, cx| {
            let loaded = crate::runtime::RUNTIME
                .spawn(async move { session.channels(&guild).await })
                .await;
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
        self.call = call;
        self.channels
            .update(cx, |channels, cx| channels.set_call(entity, cx));
    }

    /// Like Fluxer, re-reads a self-hosted instance's rules every five
    /// minutes, here while in voice, so an admin can change the ceiling
    /// mid-call. A failed refresh keeps the last successful rules.
    fn watch_instance_limits(&self, cx: &mut Context<Self>) -> Task<()> {
        let session = self.session.clone();
        cx.spawn(async move |this, cx| {
            loop {
                let session = session.clone();
                let result = crate::runtime::RUNTIME
                    .spawn(async move { session.refresh_limits().await })
                    .await;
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

    fn refresh_call_limits(&self, cx: &mut Context<Self>) {
        if let Some(call) = &self.call {
            let limits = self.limits.for_call(&call.guild, call.channel_bitrate);
            call.call.update(cx, |call, cx| call.set_limits(limits, cx));
        }
    }

    fn guild_features_changed(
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

    fn apply_live(&mut self, event: GatewayEvent, cx: &mut Context<Self>) {
        match event {
            GatewayEvent::UserTraits(user) => {
                if user.id == self.me.id
                    && let Some(traits) = user.traits
                {
                    self.limits.set_traits(traits);
                    self.refresh_call_limits(cx);
                }
            }
            GatewayEvent::GuildFeatures(guild) => {
                self.guild_features_changed(guild.id, guild.features, cx)
            }
            GatewayEvent::Message(event) => {
                self.sends.update(cx, |sends, _| sends.apply_live(&event));
                if let Some(Pane::Chat { view: chat, .. }) = &self.pane {
                    chat.update(cx, |chat, cx| chat.apply_live(event, cx));
                }
            }
            GatewayEvent::SocialReady(ready) => {
                self.friends.update(cx, |friends, cx| {
                    if let Some(relationships) = ready.relationships {
                        friends.replace(relationships, ready.users, cx);
                    }
                    friends.replace_presences(ready.presences, cx);
                });
            }
            GatewayEvent::RelationshipChanged(relationship) => {
                self.friends.update(cx, |friends, cx| {
                    friends.relationship_changed(relationship, cx);
                })
            }
            GatewayEvent::RelationshipRemoved(user) => self.friends.update(cx, |friends, cx| {
                friends.relationship_removed(user, cx);
            }),
            GatewayEvent::PresenceChanged(presence) => self.friends.update(cx, |friends, cx| {
                friends.presence_changed(presence, cx);
            }),
            GatewayEvent::MembersChunk(chunk) => {
                if let Some(Pane::Chat { view: chat, .. }) = &self.pane {
                    chat.update(cx, |chat, cx| chat.members_found(chunk, cx));
                }
            }
            GatewayEvent::MemberList(update) => {
                if let Some(members) = &self.members {
                    members
                        .view
                        .update(cx, |members, cx| members.apply_live(update, cx));
                }
            }
            GatewayEvent::GuildVoiceStates(guild) => {
                self.voice.update(cx, |voice, cx| {
                    voice.replace_guild(&guild.id, guild.voice_states, self.session.media(), cx)
                });
                self.guild_features_changed(
                    guild.id,
                    guild.properties.and_then(|p| p.features),
                    cx,
                );
            }
            GatewayEvent::VoiceState(state) => self
                .voice
                .update(cx, |voice, cx| voice.apply(state, self.session.media(), cx)),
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

    fn guild_members(
        &self,
        guild: &GuildId,
        roles: Entity<GuildRoles>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> GuildMembers {
        let (session, images) = (self.session.clone(), self.images.clone());
        let view = cx.new(|cx| {
            MemberListView::new(
                session,
                guild.clone(),
                roles,
                images,
                self.user_menu.clone(),
                cx,
            )
        });
        let ranges = cx.subscribe(&view, |this, _, event: &MemberRangesChanged, cx| {
            if this.members_open
                && let Some(Pane::Chat { view: chat, .. }) = &this.pane
                && chat.read(cx).channel_id() == &event.0
            {
                this.gateway
                    .subscribe_members(Some((event.0.clone(), event.1.clone())));
            }
        });
        let profile = cx.subscribe_in(&view, window, Self::open_profile);
        GuildMembers {
            view,
            _subscriptions: [ranges, profile],
        }
    }

    fn show_members(&self, cx: &mut Context<Self>) {
        if let (Some(Pane::Chat { view: chat, .. }), Some(members)) = (&self.pane, &self.members) {
            let id = chat.read(cx).channel_id().clone();
            members
                .view
                .update(cx, |members, cx| members.show_channel(id, cx));
        }
    }

    fn hide_members(&self, cx: &mut Context<Self>) {
        self.gateway.subscribe_members(None);
        if let Some(members) = &self.members {
            members.view.update(cx, |members, _| members.hide());
        }
    }

    fn toggle_members(&mut self, cx: &mut Context<Self>) {
        self.members_open = !self.members_open;
        if self.members_open {
            self.show_members(cx);
        } else {
            self.hide_members(cx);
        }
        cx.notify();
    }

    fn channel_header(&self, name: SharedString, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (icon, tooltip) = if self.members_open {
            (IconName::PanelRightClose, "Hide member list")
        } else {
            (IconName::PanelRightOpen, "Show member list")
        };
        h_flex()
            .h_12()
            .flex_none()
            .px_4()
            .gap_2()
            .border_b_1()
            .border_color(theme.border)
            .child(Icon::new(IconName::Hash).text_color(theme.muted_foreground))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_semibold()
                    .child(EmojiText::new(name)),
            )
            .child(
                Button::new("toggle-members")
                    .ghost()
                    .small()
                    .icon(icon)
                    .tooltip(tooltip)
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_members(cx))),
            )
    }

    fn open_image_preview(
        &mut self,
        _: &Entity<ChannelView>,
        image: &ImagePreview,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let images = self.images.clone();
        self.show_overlay(window, cx, |focus, _, _| {
            ImagePreviewOverlay::new(image.clone(), images, focus)
        });
    }

    fn open_profile<T>(
        &mut self,
        _: &Entity<T>,
        request: &ProfileRequested,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let guild = self
            .guild
            .as_ref()
            .map(|guild| guild.id.clone())
            .zip(self.roles.clone());
        let session = self.session.clone();
        let presence = match &self.members {
            Some(members) => members.view.read(cx).presence(&request.user.id),
            None => Some(self.friends.read(cx).presence(&request.user.id)),
        };
        self.show_overlay(window, cx, |focus, window, cx| {
            let request = request.clone();
            ProfileCard::new(request, session, guild, focus, window, cx).presence(presence)
        });
    }

    fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let user = self.me.clone();
        let sign_out = self.sign_out.clone();
        self.show_overlay(window, cx, |focus, _, cx| {
            SettingsOverlay::new(focus, user, sign_out, cx)
        });
    }

    /// Follows the clip watched fullscreen: shows it over everything, in a
    /// fullscreen window, and undoes both once it leaves.
    fn theater_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let stage = Theater::stage(cx).cloned();
        let showing = self
            .screening
            .as_ref()
            .map(|screening| &screening.stage.player);
        if stage.as_ref().map(|stage| &stage.player) == showing {
            return;
        }
        if let Some(screening) = self.screening.take() {
            self.close_overlay(window, cx);
            if screening.made_fullscreen && window.is_fullscreen() {
                window.toggle_fullscreen();
            }
            let shown = screening.stage.shown;
            screening
                .stage
                .player
                .update(cx, |player, _| player.resize(shown, window.scale_factor()));
        }
        let Some(stage) = stage else {
            return;
        };
        // Another overlay covers the clip; it cannot go fullscreen over it.
        if self.overlay.is_some() {
            Theater::leave(cx);
            return;
        }
        let made_fullscreen = !window.is_fullscreen();
        if made_fullscreen {
            window.toggle_fullscreen();
        }
        let shown = stage.clone();
        self.show_overlay(window, cx, |focus, window, cx| {
            VideoOverlay::new(shown, focus, window, cx)
        });
        self.screening = Some(Screening {
            stage,
            made_fullscreen,
        });
    }

    fn show_overlay<T: Render + EventEmitter<OverlayCloseRequested>>(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        build: impl FnOnce(FocusHandle, &mut Window, &mut Context<T>) -> T,
    ) {
        if self.overlay.is_some() {
            return;
        }
        let previous_focus = window.focused(cx);
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let view = cx.new(|cx| build(focus.clone(), window, cx));
        let closed = cx.subscribe_in(
            &view,
            window,
            |this, _, _: &OverlayCloseRequested, window, cx| this.close_overlay(window, cx),
        );
        self.overlay = Some(OpenOverlay {
            view: view.into(),
            focus,
            previous_focus,
            _closed: closed,
        });
        cx.notify();
    }

    /// Drops the overlay and gives focus back to what held it before, unless
    /// something outside the overlay took it, as a click beside a card does.
    fn close_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(overlay) = self.overlay.take() else {
            return;
        };
        let taken = window
            .focused(cx)
            .is_some_and(|focused| !overlay.focus.contains(&focused, window));
        match &overlay.previous_focus {
            _ if taken => {}
            Some(previous) => previous.focus(window, cx),
            None => window.blur(cx),
        }
        cx.notify();
    }
}

impl Render for MainView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pane = self.pane.as_ref().and_then(|pane| match pane {
            Pane::Friends => Some(self.friends.clone().into_any_element()),
            Pane::Chat { view: chat, .. } => {
                let name = chat.read(cx).name().clone();
                let members = self.members.as_ref().filter(|_| self.members_open);
                Some(
                    v_flex()
                        .size_full()
                        .child(self.channel_header(name, cx))
                        .child(
                            h_flex()
                                .flex_1()
                                .min_h_0()
                                .items_stretch()
                                .child(div().flex_1().min_w_0().h_full().child(chat.clone()))
                                .children(members.map(|members| members.view.clone())),
                        )
                        .into_any_element(),
                )
            }
            Pane::Voice => self
                .call
                .as_ref()
                .map(|call| call.view.clone().into_any_element()),
        });
        image_cache(self.images.clone())
            .size_full()
            .relative()
            .child(
                h_flex()
                    .size_full()
                    .child(self.servers.clone())
                    .child(self.channels.clone())
                    .child(div().flex_1().min_w_0().h_full().children(pane)),
            )
            // Deferred to draw above the stream surface.
            .children(
                self.overlay
                    .as_ref()
                    .map(|overlay| deferred(overlay.view.clone())),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{ChannelSelected, ChannelView, Context, Entity, MainView, Pane};

    impl MainView {
        pub(in crate::components) fn select_channel_for_test(
            &self,
            channel: ChannelSelected,
            cx: &mut Context<Self>,
        ) {
            self.channels.update(cx, |_, cx| cx.emit(channel));
        }

        pub(in crate::components) fn active_chat_for_test(&self) -> Option<&Entity<ChannelView>> {
            match &self.pane {
                Some(Pane::Chat { view, .. }) => Some(view),
                _ => None,
            }
        }
    }
}
