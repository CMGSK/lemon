use gpui_kit::assets::IconName;
use gpui_kit::base::h_flex;
use gpui_kit::component::{Icon, sidebar::*};
use gpui_kit::*;

use crate::api::{Authenticated, Guild, GuildId};
use crate::components::theme_toggle::ThemeToggle;
use crate::runtime::spawn_request;

pub struct ServerSidebar {
    user_name: SharedString,
    guilds: Guilds,
    selected: Option<GuildId>,
    _load: Task<()>,
}

enum Guilds {
    Loading,
    Loaded(Vec<GuildItem>),
    Failed(SharedString),
}

struct GuildItem {
    id: GuildId,
    name: SharedString,
}

pub struct GuildSelected {
    pub id: GuildId,
    pub name: SharedString,
}

impl EventEmitter<GuildSelected> for ServerSidebar {}

impl ServerSidebar {
    pub fn new(auth: &Authenticated, window: &Window, cx: &mut Context<Self>) -> Self {
        let session = auth.session.clone();
        let load = spawn_request(
            window,
            cx,
            async move { session.guilds().await },
            |this, result, _, cx| {
                this.guilds = match result {
                    Ok(guilds) => Guilds::Loaded(guilds.into_iter().map(GuildItem::from).collect()),
                    Err(error) => Guilds::Failed(error.to_string().into()),
                };
                cx.notify();
            },
        );
        Self {
            user_name: auth.user.display_name().to_owned().into(),
            guilds: Guilds::Loading,
            selected: None,
            _load: load,
        }
    }

    fn select(&mut self, id: GuildId, name: SharedString, cx: &mut Context<Self>) {
        if self.selected.as_ref() == Some(&id) {
            return;
        }
        self.selected = Some(id.clone());
        cx.emit(GuildSelected { id, name });
        cx.notify();
    }

    fn items(&self, cx: &mut Context<Self>) -> Vec<SidebarMenuItem> {
        match &self.guilds {
            Guilds::Loading => vec![SidebarMenuItem::new("Loading…").disable(true)],
            Guilds::Failed(error) => vec![SidebarMenuItem::new(error.clone()).disable(true)],
            Guilds::Loaded(guilds) => guilds
                .iter()
                .map(|guild| {
                    let (id, name) = (guild.id.clone(), guild.name.clone());
                    SidebarMenuItem::new(guild.name.clone())
                        .icon(IconName::Server)
                        .active(self.selected.as_ref() == Some(&guild.id))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.select(id.clone(), name.clone(), cx)
                        }))
                })
                .collect(),
        }
    }
}

impl From<Guild> for GuildItem {
    fn from(guild: Guild) -> Self {
        Self {
            id: guild.id,
            name: guild.name.into(),
        }
    }
}

impl Render for ServerSidebar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        Sidebar::new("servers")
            .collapsed(false)
            .collapsible(true)
            .header(
                SidebarHeader::new().child(
                    h_flex()
                        .gap_2()
                        .child(Icon::new(IconName::House))
                        .child("Home"),
                ),
            )
            .footer(
                SidebarFooter::new().child(
                    h_flex()
                        .w_full()
                        .justify_between()
                        .child(
                            h_flex()
                                .gap_2()
                                .child(Icon::new(IconName::User))
                                .child(self.user_name.clone()),
                        )
                        .child(ThemeToggle),
                ),
            )
            .child(SidebarGroup::new("Servers").child(SidebarMenu::new().children(self.items(cx))))
    }
}
