use futures::StreamExt as _;
use gpui_kit::base::h_flex;
use gpui_kit::*;

use crate::api::{Authenticated, ChannelKind, Gateway, GatewayEvent, GuildId, Session};
use crate::components::channel_list::{ChannelList, ChannelSelected};
use crate::components::chat::{Author, ChannelView};
use crate::components::guild_rail::{GuildRail, GuildSelected};
use crate::components::voice_view::VoiceView;
use crate::image_lru::ImageLru;

pub struct MainView {
    session: Session,
    me: Author,
    gateway: Gateway,
    servers: Entity<GuildRail>,
    channels: Entity<ChannelList>,
    guild: Option<GuildId>,
    pane: Option<Pane>,
    images: Entity<ImageLru>,
    _live: Task<()>,
    _subscriptions: [Subscription; 2],
}

enum Pane {
    Chat(Entity<ChannelView>),
    Voice(Entity<VoiceView>),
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
        let live = cx.spawn_in(window, async move |this, cx| {
            while let Some(event) = events.next().await {
                if this
                    .update_in(cx, |this, window, cx| this.apply_live(event, window, cx))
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
            images: ImageLru::new(cx),
            _live: live,
            _subscriptions: subscriptions,
        }
    }

    fn open(&mut self, channel: &ChannelSelected, window: &mut Window, cx: &mut Context<Self>) {
        // A second view of the joined channel would rejoin it, and the old
        // view's leave, sent on release, would then disconnect both.
        if let Some(Pane::Voice(voice)) = &self.pane
            && voice.read(cx).channel_id() == &channel.id
        {
            return;
        }
        let session = self.session.clone();
        self.pane = match channel.kind {
            ChannelKind::Voice => {
                let Some(guild) = self.guild.clone() else {
                    return;
                };
                let gateway = &self.gateway;
                Some(Pane::Voice(cx.new(|cx| {
                    VoiceView::new(session, gateway, guild, channel, cx)
                })))
            }
            _ => {
                let (me, images) = (self.me.clone(), self.images.clone());
                Some(Pane::Chat(cx.new(|cx| {
                    ChannelView::new(session, me, channel, images, window, cx)
                })))
            }
        };
        cx.notify();
    }

    fn apply_live(&mut self, event: GatewayEvent, window: &mut Window, cx: &mut Context<Self>) {
        match (event, &self.pane) {
            (GatewayEvent::Message(event), Some(Pane::Chat(chat))) => {
                chat.update(cx, |chat, cx| chat.apply_live(event, cx));
            }
            (GatewayEvent::VoiceServer(server), Some(Pane::Voice(voice))) => {
                voice.update(cx, |voice, cx| voice.connect(server, window, cx));
            }
            _ => {}
        }
    }
}

impl Render for MainView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let pane = self.pane.as_ref().map(|pane| match pane {
            Pane::Chat(chat) => chat.clone().into_any_element(),
            Pane::Voice(voice) => voice.clone().into_any_element(),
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
