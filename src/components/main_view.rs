use futures::StreamExt as _;
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _, StyledExt as _,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::*;

use crate::api::{Authenticated, ChannelKind, Gateway, GatewayEvent, GuildId, Session};
use crate::components::channel_list::{ChannelList, ChannelSelected};
use crate::components::chat::{Author, ChannelView, ImagePreview};
use crate::components::guild_rail::{GuildRail, GuildSelected};
use crate::components::member_list::{MemberListView, MemberRangesChanged};
use crate::components::voice_view::VoiceView;
use crate::image_lru::ImageLru;
use crate::voice::{CallEvent, VoiceCall};

pub struct MainView {
    session: Session,
    me: Author,
    gateway: Gateway,
    servers: Entity<GuildRail>,
    channels: Entity<ChannelList>,
    guild: Option<GuildId>,
    pane: Option<Pane>,
    members: Option<GuildMembers>,
    members_open: bool,
    image_preview: Option<ImagePreviewOverlay>,
    /// Outlives switching to a chat or another guild. Dropping it leaves.
    call: Option<Call>,
    images: Entity<ImageLru>,
    _live: Task<()>,
    _subscriptions: [Subscription; 2],
}

enum Pane {
    Chat {
        view: Entity<ChannelView>,
        _image_preview_subscription: Subscription,
    },
    /// Shows the call.
    Voice,
}

struct ImagePreviewOverlay {
    image: ImagePreview,
    zoomed: bool,
    focus: FocusHandle,
    previous_focus: Option<FocusHandle>,
}

struct Call {
    call: Entity<VoiceCall>,
    view: Entity<VoiceView>,
    _events: Subscription,
}

struct GuildMembers {
    view: Entity<MemberListView>,
    _ranges: Subscription,
}

impl MainView {
    pub fn new(auth: &Authenticated, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let me = Author::new(&auth.user, auth.session.media());
        let servers = cx.new(|cx| GuildRail::new(auth.session.clone(), window, cx));
        let channels = cx.new(|_| ChannelList::new(auth.session.clone(), me.clone()));
        let subscriptions = [
            cx.subscribe_in(
                &servers,
                window,
                |this, _, guild: &GuildSelected, window, cx| {
                    this.gateway.focus_guild(guild.id.clone());
                    this.guild = Some(guild.id.clone());
                    this.pane = None;
                    this.members = Some(this.guild_members(&guild.id, cx));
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
            me,
            gateway,
            servers,
            channels,
            guild: None,
            pane: None,
            members: None,
            members_open: true,
            image_preview: None,
            call: None,
            images: ImageLru::new(cx),
            _live: live,
            _subscriptions: subscriptions,
        }
    }

    fn open(&mut self, channel: &ChannelSelected, window: &mut Window, cx: &mut Context<Self>) {
        let session = self.session.clone();
        if channel.kind != ChannelKind::Voice {
            let (me, images) = (self.me.clone(), self.images.clone());
            let view = cx.new(|cx| ChannelView::new(session, me, channel, images, window, cx));
            let image_preview_subscription =
                cx.subscribe_in(&view, window, Self::open_image_preview);
            self.pane = Some(Pane::Chat {
                view,
                _image_preview_subscription: image_preview_subscription,
            });
            if self.members_open {
                self.show_members(window, cx);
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
            let Some(guild) = self.guild.clone() else {
                return;
            };
            let gateway = &self.gateway;
            let (id, name) = (channel.id.clone(), channel.name.clone());
            let call = cx.new(|_| VoiceCall::new(gateway, guild, id, name));
            let view = cx.new(|cx| VoiceView::new(session, call.clone(), window, cx));
            let events = cx.subscribe(&call, |this, _, event: &CallEvent, cx| {
                if let CallEvent::Left = event {
                    this.leave(cx);
                }
            });
            // Joining moves the gateway's voice state first, so the old
            // call's leave no longer matches and is ignored.
            self.call = Some(Call {
                call,
                view,
                _events: events,
            });
        }
        if self.members_open && matches!(self.pane, Some(Pane::Chat { .. })) {
            self.hide_members(cx);
        }
        self.pane = Some(Pane::Voice);
        cx.notify();
    }

    fn leave(&mut self, cx: &mut Context<Self>) {
        self.call = None;
        if matches!(self.pane, Some(Pane::Voice)) {
            self.pane = None;
        }
        cx.notify();
    }

    fn apply_live(&mut self, event: GatewayEvent, cx: &mut Context<Self>) {
        match event {
            GatewayEvent::Message(event) => {
                if let Some(Pane::Chat { view: chat, .. }) = &self.pane {
                    chat.update(cx, |chat, cx| chat.apply_live(event, cx));
                }
            }
            GatewayEvent::MemberList(update) => {
                if let Some(members) = &self.members {
                    members
                        .view
                        .update(cx, |members, cx| members.apply_live(update, cx));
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

    fn guild_members(&self, guild: &GuildId, cx: &mut Context<Self>) -> GuildMembers {
        let view = cx
            .new(|_| MemberListView::new(self.session.clone(), guild.clone(), self.images.clone()));
        let ranges = cx.subscribe(&view, |this, _, event: &MemberRangesChanged, cx| {
            if this.members_open
                && let Some(Pane::Chat { view: chat, .. }) = &this.pane
                && chat.read(cx).channel_id() == &event.0
            {
                this.gateway
                    .subscribe_members(Some((event.0.clone(), event.1.clone())));
            }
        });
        GuildMembers {
            view,
            _ranges: ranges,
        }
    }

    fn show_members(&self, window: &Window, cx: &mut Context<Self>) {
        if let (Some(Pane::Chat { view: chat, .. }), Some(members)) = (&self.pane, &self.members) {
            let id = chat.read(cx).channel_id().clone();
            members
                .view
                .update(cx, |members, cx| members.show_channel(id, window, cx));
        }
    }

    fn hide_members(&self, cx: &mut Context<Self>) {
        self.gateway.subscribe_members(None);
        if let Some(members) = &self.members {
            members.view.update(cx, |members, _| members.hide());
        }
    }

    fn toggle_members(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.members_open = !self.members_open;
        if self.members_open {
            self.show_members(window, cx);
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
                    .child(name),
            )
            .child(
                Button::new("toggle-members")
                    .ghost()
                    .small()
                    .icon(icon)
                    .tooltip(tooltip)
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_members(window, cx))),
            )
    }

    fn open_image_preview(
        &mut self,
        _: &Entity<ChannelView>,
        image: &ImagePreview,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focus = cx.focus_handle();
        let previous_focus = window.focused(cx);
        focus.focus(window, cx);
        self.image_preview = Some(ImagePreviewOverlay {
            image: image.clone(),
            zoomed: false,
            focus,
            previous_focus,
        });
        cx.notify();
    }

    fn close_image_preview(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(previous) = self
            .image_preview
            .take()
            .and_then(|preview| preview.previous_focus)
        {
            previous.focus(window, cx);
        } else {
            window.blur(cx);
        }
        cx.notify();
    }

    fn toggle_image_preview_zoom(
        &mut self,
        _: &ClickEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(preview) = &mut self.image_preview {
            preview.zoomed = !preview.zoomed;
            cx.notify();
        }
    }

    fn render_image_preview(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Deferred> {
        let preview = self.image_preview.as_ref()?;
        let full_size = Resource::Uri(preview.image.full_size_url.clone().into());
        let decoded = self
            .images
            .update(cx, |cache, cx| cache.load(&full_size, window, cx));
        // Only the content's own bounds block clicks on the backdrop.
        let content = div().id("image-preview-content").flex_none().occlude();
        let content = match decoded {
            Some(Ok(decoded)) => {
                let natural = decoded.size(0).map(|side| px(side.0 as f32));
                let viewport = window.viewport_size();
                let fit_scale = (viewport.width * 0.7 / natural.width)
                    .min(viewport.height * 0.7 / natural.height)
                    .min(1.0);
                let scale = if preview.zoomed {
                    fit_scale * 2.5
                } else {
                    fit_scale
                };
                content
                    .w(natural.width * scale)
                    .h(natural.height * scale)
                    .cursor_pointer()
                    .on_click(cx.listener(Self::toggle_image_preview_zoom))
                    .child(img(decoded).id("preview-image").size_full())
            }
            Some(Err(_)) => content
                .rounded_md()
                .bg(rgb(0x202020))
                .p_4()
                .child("Couldn't load this image."),
            None => content.child(Spinner::new()),
        };

        Some(
            deferred(
                div()
                    .id("image-preview")
                    .track_focus(&preview.focus)
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(white())
                    .child(
                        div()
                            .id("image-backdrop")
                            .absolute()
                            .inset_0()
                            .bg(rgba(0x000000cc))
                            .occlude()
                            .on_click(cx.listener(Self::close_image_preview)),
                    )
                    .child(content),
            )
            .with_priority(1),
        )
    }
}

impl Render for MainView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pane = self.pane.as_ref().and_then(|pane| match pane {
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
            .children(self.render_image_preview(window, cx))
    }
}
