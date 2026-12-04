use futures::StreamExt as _;
use gpui_kit::base::h_flex;
use gpui_kit::*;

use crate::api::{Authenticated, ChannelKind, Gateway, GatewayEvent, GuildId, Session};
use crate::components::channel_list::{ChannelList, ChannelSelected};
use crate::components::chat::{Author, ChannelView};
use crate::components::guild_rail::{GuildRail, GuildSelected};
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
    /// Outlives switching to a chat or another guild. Dropping it leaves.
    call: Option<Call>,
    images: Entity<ImageLru>,
    _live: Task<()>,
    _subscriptions: [Subscription; 2],
}

enum Pane {
    Chat(Entity<ChannelView>),
    /// Shows the call.
    Voice,
}

struct Call {
    call: Entity<VoiceCall>,
    view: Entity<VoiceView>,
    _events: Subscription,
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
            self.pane =
                Some(Pane::Chat(cx.new(|cx| {
                    ChannelView::new(session, me, channel, images, window, cx)
                })));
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
                if let Some(Pane::Chat(chat)) = &self.pane {
                    chat.update(cx, |chat, cx| chat.apply_live(event, cx));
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
}

impl Render for MainView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let pane = self.pane.as_ref().and_then(|pane| match pane {
            Pane::Chat(chat) => Some(chat.clone().into_any_element()),
            Pane::Voice => self
                .call
                .as_ref()
                .map(|call| call.view.clone().into_any_element()),
        });
        image_cache(self.images.clone()).size_full().child(
            h_flex()
                .size_full()
                .child(self.servers.clone())
                .child(self.channels.clone())
                .child(div().flex_1().min_w_0().h_full().children(pane)),
        )
    }
}
