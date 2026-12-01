use gpui_kit::base::h_flex;
use gpui_kit::*;

use crate::api::Authenticated;
use crate::components::channel_list::ChannelList;
use crate::components::sidebar::{GuildSelected, ServerSidebar};

pub struct MainView {
    servers: Entity<ServerSidebar>,
    channels: Entity<ChannelList>,
    _guild_selected: Subscription,
}

impl MainView {
    pub fn new(auth: &Authenticated, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let servers = cx.new(|cx| ServerSidebar::new(auth, window, cx));
        let channels = cx.new(|_| ChannelList::new(auth.session.clone()));
        let guild_selected = cx.subscribe_in(
            &servers,
            window,
            |this, _, guild: &GuildSelected, window, cx| {
                this.channels
                    .update(cx, |channels, cx| channels.show_guild(guild, window, cx));
            },
        );
        Self {
            servers,
            channels,
            _guild_selected: guild_selected,
        }
    }
}

impl Render for MainView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .size_full()
            .child(self.servers.clone())
            .child(self.channels.clone())
            .child(div().flex_1())
    }
}
