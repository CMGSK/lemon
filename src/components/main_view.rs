use futures::StreamExt as _;
use gpui_kit::base::h_flex;
use gpui_kit::*;

use crate::api::{Authenticated, Gateway, GatewayEvent, Session};
use crate::components::channel_list::{ChannelList, ChannelSelected};
use crate::components::chat::{Author, ChannelView};
use crate::components::guild_rail::{GuildRail, GuildSelected};

pub struct MainView {
    session: Session,
    me: Author,
    gateway: Gateway,
    servers: Entity<GuildRail>,
    channels: Entity<ChannelList>,
    chat: Option<Entity<ChannelView>>,
    _live: Task<()>,
    _subscriptions: [Subscription; 2],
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
                    let (session, me) = (this.session.clone(), this.me.clone());
                    this.chat =
                        Some(cx.new(|cx| ChannelView::new(session, me, channel, window, cx)));
                    cx.notify();
                },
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
            chat: None,
            _live: live,
            _subscriptions: subscriptions,
        }
    }

    fn apply_live(&mut self, event: GatewayEvent, cx: &mut Context<Self>) {
        if let Some(chat) = &self.chat {
            chat.update(cx, |chat, cx| chat.apply_live(event, cx));
        }
    }
}

impl Render for MainView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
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
            )
    }
}
