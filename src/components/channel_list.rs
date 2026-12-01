use gpui_kit::assets::IconName;
use gpui_kit::component::{StyledExt as _, sidebar::*};
use gpui_kit::*;

use crate::api::{Channel, ChannelKind, ChannelTree, Session};
use crate::components::sidebar::GuildSelected;
use crate::runtime::spawn_request;

pub struct ChannelList {
    session: Session,
    guild: Option<GuildView>,
}

struct GuildView {
    name: SharedString,
    channels: Channels,
    _load: Task<()>,
}

enum Channels {
    Loading,
    Loaded(Vec<SidebarMenuItem>),
    Failed(SharedString),
}

impl ChannelList {
    pub fn new(session: Session) -> Self {
        Self {
            session,
            guild: None,
        }
    }

    pub fn show_guild(&mut self, guild: &GuildSelected, window: &Window, cx: &mut Context<Self>) {
        let (session, id) = (self.session.clone(), guild.id.clone());
        let load = spawn_request(
            window,
            cx,
            async move { session.channels(&id).await },
            |this, result, _, cx| {
                if let Some(guild) = &mut this.guild {
                    guild.channels = match result {
                        Ok(tree) => Channels::Loaded(menu_items(tree)),
                        Err(error) => Channels::Failed(error.to_string().into()),
                    };
                    cx.notify();
                }
            },
        );
        self.guild = Some(GuildView {
            name: guild.name.clone(),
            channels: Channels::Loading,
            _load: load,
        });
        cx.notify();
    }
}

fn menu_items(tree: ChannelTree) -> Vec<SidebarMenuItem> {
    let uncategorized = tree.uncategorized.into_iter().map(channel_item);
    let categories = tree.categories.into_iter().map(|category| {
        SidebarMenuItem::new(category.name)
            .default_open(true)
            .click_to_toggle(true)
            .children(category.channels.into_iter().map(channel_item))
    });
    uncategorized.chain(categories).collect()
}

fn channel_item(channel: Channel) -> SidebarMenuItem {
    let icon = match channel.kind {
        ChannelKind::Voice => IconName::Volume2,
        ChannelKind::Announcement => IconName::Megaphone,
        ChannelKind::Forum => IconName::MessagesSquare,
        ChannelKind::Media => IconName::Image,
        ChannelKind::Link => IconName::Link,
        ChannelKind::Category => IconName::Folder,
        ChannelKind::Text | ChannelKind::Other(_) => IconName::Hash,
    };
    SidebarMenuItem::new(channel.name.unwrap_or_default()).icon(icon)
}

impl Render for ChannelList {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let (title, items) = match &self.guild {
            None => (
                SharedString::new_static("Channels"),
                vec![SidebarMenuItem::new("Pick a server").disable(true)],
            ),
            Some(guild) => {
                let items = match &guild.channels {
                    Channels::Loading => vec![SidebarMenuItem::new("Loading…").disable(true)],
                    Channels::Loaded(items) => items.clone(),
                    Channels::Failed(error) => {
                        vec![SidebarMenuItem::new(error.clone()).disable(true)]
                    }
                };
                (guild.name.clone(), items)
            }
        };
        Sidebar::new("channels")
            .collapsible(false)
            .header(SidebarHeader::new().font_semibold().child(title))
            .child(SidebarMenu::new().children(items))
    }
}
