use futures::StreamExt as _;
use gpui_kit::base::h_flex;
use gpui_kit::*;

use crate::api::{Authenticated, Gateway, GatewayEvent, GuildId, Session};
use crate::components::channel_list::{ChannelList, ChannelSelected, VoiceChannelClicked};
use crate::components::chat::{Author, ChannelView};
use crate::components::guild_rail::{GuildRail, GuildSelected};
use crate::image_lru::ImageLru;
use crate::voice::VoiceCall;

pub struct MainView {
    session: Session,
    me: Author,
    gateway: Gateway,
    servers: Entity<GuildRail>,
    channels: Entity<ChannelList>,
    chat: Option<Entity<ChannelView>>,
    images: Entity<ImageLru>,
    guild: Option<GuildId>,
    call: Entity<VoiceCall>,
    _live: Task<()>,
    _subscriptions: [Subscription; 3],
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
                    this.chat = None;
                    this.channels
                        .update(cx, |channels, cx| channels.show_guild(guild, window, cx));
                    cx.notify();
                },
            ),
            cx.subscribe_in(
                &channels,
                window,
                |this, _, channel: &ChannelSelected, window, cx| {
                    let (session, me, images) =
                        (this.session.clone(), this.me.clone(), this.images.clone());
                    this.chat = Some(
                        cx.new(|cx| ChannelView::new(session, me, channel, images, window, cx)),
                    );
                    cx.notify();
                },
            ),
            cx.subscribe(&channels, |this, _, clicked: &VoiceChannelClicked, cx| {
                let Some(guild) = this.guild.clone() else {
                    return;
                };
                this.call
                    .update(cx, |call, _| call.toggle(guild, clicked.id.clone()));
            }),
        ];

        let (gateway, mut events) = Gateway::connect(&auth.session);
        let call = cx.new(|_| VoiceCall::new(gateway.voice_states()));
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
            chat: None,
            images: ImageLru::new(cx),
            guild: None,
            call,
            _live: live,
            _subscriptions: subscriptions,
        }
    }

    fn apply_live(&mut self, event: GatewayEvent, cx: &mut Context<Self>) {
        match event {
            GatewayEvent::Message(event) => {
                if let Some(chat) = &self.chat {
                    chat.update(cx, |chat, cx| chat.apply_live(event, cx));
                }
            }
            GatewayEvent::Voice(event) => self.call.update(cx, |call, cx| call.apply(event, cx)),
        }
    }
}

impl Render for MainView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        image_cache(self.images.clone()).size_full().child(
            h_flex()
                .size_full()
                .child(self.servers.clone())
                .child(self.channels.clone())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .children(self.chat.clone()),
                ),
        )
    }
}
