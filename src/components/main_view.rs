use gpui_kit::base::h_flex;
use gpui_kit::*;

use crate::api::{Authenticated, Session};
use crate::components::channel_list::{ChannelList, ChannelSelected};
use crate::components::chat::{Author, ChannelView};
use crate::components::sidebar::{GuildSelected, ServerSidebar};

pub struct MainView {
    session: Session,
    me: Author,
    servers: Entity<ServerSidebar>,
    channels: Entity<ChannelList>,
    chat: Option<Entity<ChannelView>>,
    _subscriptions: [Subscription; 2],
}

impl MainView {
    pub fn new(auth: &Authenticated, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let servers = cx.new(|cx| ServerSidebar::new(auth, window, cx));
        let channels = cx.new(|_| ChannelList::new(auth.session.clone()));
        let subscriptions = [
            cx.subscribe_in(
                &servers,
                window,
                |this, _, guild: &GuildSelected, window, cx| {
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
        Self {
            session: auth.session.clone(),
            me: Author::new(&auth.user, auth.session.media()),
            servers,
            channels,
            chat: None,
            _subscriptions: subscriptions,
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
