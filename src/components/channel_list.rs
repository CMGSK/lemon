use gpui_kit::assets::IconName;
use gpui_kit::component::{StyledExt as _, sidebar::*};
use gpui_kit::*;

use crate::api::{Channel, ChannelId, ChannelKind, ChannelTree, Session};
use crate::components::sidebar::GuildSelected;
use crate::runtime::spawn_request;

pub struct ChannelList {
    session: Session,
    guild: Option<GuildView>,
}

struct GuildView {
    name: SharedString,
    channels: Channels,
    selected: Option<ChannelId>,
    _load: Task<()>,
}

enum Channels {
    Loading,
    Loaded(ChannelTree),
    Failed(SharedString),
}

#[derive(Clone)]
pub struct ChannelSelected {
    pub id: ChannelId,
    pub name: SharedString,
}

impl EventEmitter<ChannelSelected> for ChannelList {}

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
                        Ok(tree) => Channels::Loaded(tree),
                        Err(error) => Channels::Failed(error.to_string().into()),
                    };
                    cx.notify();
                }
            },
        );
        self.guild = Some(GuildView {
            name: guild.name.clone(),
            channels: Channels::Loading,
            selected: None,
            _load: load,
        });
        cx.notify();
    }

    fn select(&mut self, channel: ChannelSelected, cx: &mut Context<Self>) {
        let Some(guild) = &mut self.guild else {
            return;
        };
        if guild.selected.as_ref() == Some(&channel.id) {
            return;
        }
        guild.selected = Some(channel.id.clone());
        cx.emit(channel);
        cx.notify();
    }

    fn menu_items(
        tree: &ChannelTree,
        selected: Option<&ChannelId>,
        cx: &mut Context<Self>,
    ) -> Vec<SidebarMenuItem> {
        let mut item = |channel: &Channel| Self::channel_item(channel, selected, cx);
        let mut items: Vec<_> = tree.uncategorized.iter().map(&mut item).collect();
        for category in &tree.categories {
            items.push(
                SidebarMenuItem::new(category.name.clone())
                    .default_open(true)
                    .click_to_toggle(true)
                    .children(category.channels.iter().map(&mut item)),
            );
        }
        items
    }

    fn channel_item(
        channel: &Channel,
        selected: Option<&ChannelId>,
        cx: &mut Context<Self>,
    ) -> SidebarMenuItem {
        let icon = match channel.kind {
            ChannelKind::Voice => IconName::Volume2,
            ChannelKind::Announcement => IconName::Megaphone,
            ChannelKind::Forum => IconName::MessagesSquare,
            ChannelKind::Media => IconName::Image,
            ChannelKind::Link => IconName::Link,
            ChannelKind::Category => IconName::Folder,
            ChannelKind::Text | ChannelKind::Other(_) => IconName::Hash,
        };
        let name: SharedString = channel.name.clone().unwrap_or_default().into();
        let item = SidebarMenuItem::new(name.clone()).icon(icon);
        if !matches!(channel.kind, ChannelKind::Text | ChannelKind::Announcement) {
            return item;
        }
        let selection = ChannelSelected {
            id: channel.id.clone(),
            name,
        };
        item.active(selected == Some(&channel.id))
            .on_click(cx.listener(move |this, _, _, cx| this.select(selection.clone(), cx)))
    }
}

impl Render for ChannelList {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (title, items) = match &self.guild {
            None => (
                SharedString::new_static("Channels"),
                vec![SidebarMenuItem::new("Pick a server").disable(true)],
            ),
            Some(guild) => {
                let items = match &guild.channels {
                    Channels::Loading => vec![SidebarMenuItem::new("Loading…").disable(true)],
                    Channels::Loaded(tree) => Self::menu_items(tree, guild.selected.as_ref(), cx),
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
