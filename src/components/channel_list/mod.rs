mod category_header;
mod channel_row;
mod guild_header;

use std::collections::HashSet;

use gpui_kit::component::{ActiveTheme as _, spinner::Spinner};
use gpui_kit::*;

use crate::api::{Channel, ChannelId, ChannelKind, ChannelTree, Session};
use crate::components::chat::Author;
use crate::components::guild_rail::GuildSelected;
use crate::components::loadable::Loadable;
use crate::components::user_panel::UserPanel;
use crate::runtime::spawn_request;
use category_header::CategoryHeader;
use channel_row::ChannelRow;
use guild_header::GuildHeader;

pub struct ChannelList {
    session: Session,
    me: Author,
    guild: Option<GuildView>,
}

struct GuildView {
    name: SharedString,
    banner: Option<SharedString>,
    channels: Loadable<ChannelTree>,
    selected: Option<ChannelId>,
    collapsed: HashSet<usize>,
    _load: Task<()>,
}

#[derive(Clone)]
pub struct ChannelSelected {
    pub id: ChannelId,
    pub name: SharedString,
}

impl EventEmitter<ChannelSelected> for ChannelList {}

#[derive(Clone)]
pub struct VoiceChannelClicked {
    pub id: ChannelId,
}

impl EventEmitter<VoiceChannelClicked> for ChannelList {}

impl ChannelList {
    pub fn new(session: Session, me: Author) -> Self {
        Self {
            session,
            me,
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
                    guild.channels = result.into();
                    cx.notify();
                }
            },
        );
        self.guild = Some(GuildView {
            name: guild.name.clone(),
            banner: guild.banner.clone(),
            channels: Loadable::Loading,
            selected: None,
            collapsed: HashSet::new(),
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

    fn toggle_category(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(guild) = &mut self.guild {
            if !guild.collapsed.remove(&index) {
                guild.collapsed.insert(index);
            }
            cx.notify();
        }
    }

    fn render_rows(guild: &GuildView, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let tree = match &guild.channels {
            Loadable::Loading => {
                let spinner = div().flex().justify_center().py_4().child(Spinner::new());
                return vec![spinner.into_any_element()];
            }
            Loadable::Failed(error) => {
                let error = div()
                    .px_4()
                    .text_sm()
                    .text_color(cx.theme().danger)
                    .child(error.clone());
                return vec![error.into_any_element()];
            }
            Loadable::Loaded(tree) => tree,
        };
        let selected = guild.selected.as_ref();
        let mut rows: Vec<AnyElement> = tree
            .uncategorized
            .iter()
            .map(|channel| Self::render_channel(channel, selected, cx))
            .collect();
        for (index, category) in tree.categories.iter().enumerate() {
            let collapsed = guild.collapsed.contains(&index);
            rows.push(
                CategoryHeader::new(
                    ("category", index),
                    category.name.clone().into(),
                    collapsed,
                    cx.listener(move |this, _, _, cx| this.toggle_category(index, cx)),
                )
                .into_any_element(),
            );
            rows.extend(
                category
                    .channels
                    .iter()
                    .filter(|channel| !collapsed || selected == Some(&channel.id))
                    .map(|channel| Self::render_channel(channel, selected, cx)),
            );
        }
        rows
    }

    fn render_channel(
        channel: &Channel,
        selected: Option<&ChannelId>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let name: SharedString = channel.name.clone().unwrap_or_default().into();
        let is_selected = selected == Some(&channel.id);
        let row = ChannelRow::new(
            SharedString::from(channel.id.as_str().to_owned()),
            channel.kind,
            name.clone(),
        )
        .selected(is_selected);
        if channel.kind == ChannelKind::Voice {
            let clicked = VoiceChannelClicked {
                id: channel.id.clone(),
            };
            return row
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(clicked.clone())))
                .into_any_element();
        }
        let opens = matches!(channel.kind, ChannelKind::Text | ChannelKind::Announcement);
        if !opens || is_selected {
            return row.into_any_element();
        }
        let selection = ChannelSelected {
            id: channel.id.clone(),
            name,
        };
        row.on_click(cx.listener(move |this, _, _, cx| this.select(selection.clone(), cx)))
            .into_any_element()
    }
}

impl Render for ChannelList {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (header, rows) = match &self.guild {
            Some(guild) => (
                Some(GuildHeader::new(guild.name.clone(), guild.banner.clone())),
                Self::render_rows(guild, cx),
            ),
            None => (None, Vec::new()),
        };
        div()
            .w(px(240.))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .bg(cx.theme().sidebar)
            .border_l_1()
            .border_r_1()
            .border_color(cx.theme().sidebar_border)
            .children(header)
            .child(
                div()
                    .id("channels")
                    .flex_1()
                    .min_h_0()
                    .py_2()
                    .overflow_y_scroll()
                    .children(rows),
            )
            .child(UserPanel::new(self.me.clone()))
    }
}
