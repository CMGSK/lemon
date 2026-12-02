use std::collections::HashSet;

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, StyledExt as _, spinner::Spinner};
use gpui_kit::*;

use crate::api::{Channel, ChannelId, ChannelKind, ChannelTree, Session};
use crate::components::chat::Author;
use crate::components::guild_rail::GuildSelected;
use crate::components::theme_toggle::ThemeToggle;
use crate::components::user_avatar::UserAvatar;
use crate::runtime::spawn_request;

/// The open guild's channels, with the signed-in user at the bottom.
pub struct ChannelList {
    session: Session,
    me: Author,
    guild: Option<GuildView>,
}

struct GuildView {
    name: SharedString,
    banner: Option<SharedString>,
    channels: Channels,
    selected: Option<ChannelId>,
    /// Indices of folded categories.
    collapsed: HashSet<usize>,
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
            banner: guild.banner.clone(),
            channels: Channels::Loading,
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

    fn render_header(guild: &GuildView, cx: &App) -> AnyElement {
        let title = div()
            .h_12()
            .px_4()
            .flex()
            .items_center()
            .font_semibold()
            .truncate()
            .child(guild.name.clone());
        let Some(banner) = guild.banner.clone() else {
            return title
                .flex_none()
                .border_b_1()
                .border_color(cx.theme().sidebar_border)
                .into_any_element();
        };
        div()
            .relative()
            .flex_none()
            .h(px(136.))
            .overflow_hidden()
            .child(img(banner).size_full().object_fit(ObjectFit::Cover))
            .child(
                // Darken the top so the name reads on any banner.
                title
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .text_color(white())
                    .bg(linear_gradient(
                        180.,
                        linear_color_stop(black().opacity(0.6), 0.),
                        linear_color_stop(black().opacity(0.), 1.),
                    )),
            )
            .into_any_element()
    }

    fn render_rows(guild: &GuildView, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let tree = match &guild.channels {
            Channels::Loading => {
                return vec![
                    div()
                        .flex()
                        .justify_center()
                        .py_4()
                        .child(Spinner::new())
                        .into_any_element(),
                ];
            }
            Channels::Failed(error) => {
                return vec![
                    div()
                        .px_4()
                        .text_sm()
                        .text_color(cx.theme().danger)
                        .child(error.clone())
                        .into_any_element(),
                ];
            }
            Channels::Loaded(tree) => tree,
        };
        let selected = guild.selected.as_ref();
        let mut rows: Vec<AnyElement> = tree
            .uncategorized
            .iter()
            .map(|channel| Self::render_channel(channel, selected, cx))
            .collect();
        for (index, category) in tree.categories.iter().enumerate() {
            let collapsed = guild.collapsed.contains(&index);
            rows.push(Self::render_category(index, &category.name, collapsed, cx));
            // A folded category still shows the open channel.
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

    fn render_category(
        index: usize,
        name: &str,
        collapsed: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        div()
            .id(("category", index))
            .mt_4()
            .mb_1()
            .px_4()
            .flex()
            .items_center()
            .justify_between()
            .text_xs()
            .font_semibold()
            .text_color(theme.muted_foreground)
            .hover(|this| this.text_color(theme.foreground))
            .cursor_pointer()
            .child(div().truncate().child(name.to_owned()))
            .child(
                Icon::new(if collapsed {
                    IconName::ChevronRight
                } else {
                    IconName::ChevronDown
                })
                .xsmall(),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_category(index, cx)))
            .into_any_element()
    }

    fn render_channel(
        channel: &Channel,
        selected: Option<&ChannelId>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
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
        let is_selected = selected == Some(&channel.id);
        let opens = matches!(channel.kind, ChannelKind::Text | ChannelKind::Announcement);
        let theme = cx.theme();
        let (accent, foreground) = (theme.sidebar_accent, theme.foreground);

        let row = div()
            .id(SharedString::from(channel.id.as_str().to_owned()))
            .mx_2()
            .px_2()
            .h_8()
            .flex()
            .items_center()
            .gap_1p5()
            .rounded_md()
            .text_color(theme.muted_foreground)
            .child(Icon::new(icon).small())
            .child(div().flex_1().min_w_0().truncate().child(name.clone()));
        if is_selected {
            return row.bg(accent).text_color(foreground).into_any_element();
        }
        let row = row.hover(move |this| this.bg(accent.opacity(0.5)).text_color(foreground));
        if !opens {
            return row.into_any_element();
        }
        let selection = ChannelSelected {
            id: channel.id.clone(),
            name,
        };
        row.cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.select(selection.clone(), cx)))
            .into_any_element()
    }

    fn render_user_panel(&self, cx: &App) -> impl IntoElement {
        div()
            .h(px(56.))
            .flex_none()
            .px_2()
            .flex()
            .items_center()
            .gap_2()
            .border_t_1()
            .border_color(cx.theme().sidebar_border)
            .child(UserAvatar::new(self.me.name.clone(), self.me.avatar.clone()).size(px(32.)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .font_semibold()
                    .child(self.me.name.clone()),
            )
            .child(ThemeToggle)
    }
}

impl Render for ChannelList {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (header, rows) = match &self.guild {
            Some(guild) => (
                Some(Self::render_header(guild, cx)),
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
            .child(self.render_user_panel(cx))
    }
}
