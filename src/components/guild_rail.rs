use gpui_kit::component::{ActiveTheme as _, StyledExt as _, spinner::Spinner, tooltip::Tooltip};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::api::{Guild, GuildId, Session};
use crate::runtime::spawn_request;

const ICON_SIZE: f32 = 48.;

/// The narrow column of guild icons on the far left.
pub struct GuildRail {
    guilds: Guilds,
    selected: Option<GuildId>,
    _load: Task<()>,
}

enum Guilds {
    Loading,
    Loaded(Vec<GuildSelected>),
    Failed(SharedString),
}

#[derive(Clone)]
pub struct GuildSelected {
    pub id: GuildId,
    pub name: SharedString,
    pub icon: Option<SharedString>,
    pub banner: Option<SharedString>,
}

impl EventEmitter<GuildSelected> for GuildRail {}

impl GuildRail {
    pub fn new(session: Session, window: &Window, cx: &mut Context<Self>) -> Self {
        let media = session.media().clone();
        let load = spawn_request(
            window,
            cx,
            async move { session.guilds().await },
            move |this, result, _, cx| {
                this.guilds = match result {
                    Ok(guilds) => Guilds::Loaded(
                        guilds
                            .iter()
                            .map(|guild| GuildSelected::new(guild, &media))
                            .collect(),
                    ),
                    Err(error) => Guilds::Failed(error.to_string().into()),
                };
                // Open the first guild so the window never starts empty.
                if let Guilds::Loaded(guilds) = &this.guilds
                    && let Some(first) = guilds.first().cloned()
                {
                    this.select(first, cx);
                }
                cx.notify();
            },
        );
        Self {
            guilds: Guilds::Loading,
            selected: None,
            _load: load,
        }
    }

    fn select(&mut self, guild: GuildSelected, cx: &mut Context<Self>) {
        if self.selected.as_ref() == Some(&guild.id) {
            return;
        }
        self.selected = Some(guild.id.clone());
        cx.emit(guild);
        cx.notify();
    }

    fn render_guild(
        &self,
        index: usize,
        guild: &GuildSelected,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let selected = self.selected.as_ref() == Some(&guild.id);
        let theme = cx.theme();
        let icon = match &guild.icon {
            Some(url) => img(url.clone())
                .size_full()
                .object_fit(ObjectFit::Cover)
                .into_any_element(),
            None => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .font_semibold()
                .child(initials(&guild.name))
                .into_any_element(),
        };
        let group = SharedString::from(format!("guild-{index}"));
        let name = guild.name.clone();
        let selection = guild.clone();

        div()
            .id(index)
            .group(group.clone())
            .relative()
            .w_full()
            .flex()
            .justify_center()
            .cursor_pointer()
            .child(
                // The pill on the left edge: full height when selected, a
                // stub on hover.
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .flex()
                    .items_center()
                    .child(div().w_1().rounded_r_md().bg(theme.foreground).map(|pill| {
                        if selected {
                            pill.h_10()
                        } else {
                            pill.h_0().group_hover(group.clone(), |pill| pill.h_5())
                        }
                    })),
            )
            .child(
                div()
                    .size(px(ICON_SIZE))
                    .overflow_hidden()
                    .bg(if selected {
                        theme.primary
                    } else {
                        theme.secondary
                    })
                    .text_color(if selected {
                        theme.primary_foreground
                    } else {
                        theme.secondary_foreground
                    })
                    .map(|tile| {
                        if selected {
                            tile.rounded_xl()
                        } else {
                            tile.rounded_full()
                                .group_hover(group, |tile| tile.rounded_xl())
                        }
                    })
                    .child(icon),
            )
            .tooltip(move |window, cx| Tooltip::new(name.clone()).build(window, cx))
            .on_click(cx.listener(move |this, _, _, cx| this.select(selection.clone(), cx)))
    }
}

impl GuildSelected {
    fn new(guild: &Guild, media: &crate::api::Media) -> Self {
        Self {
            id: guild.id.clone(),
            name: guild.name.clone().into(),
            icon: media.guild_icon(guild).map(Into::into),
            banner: media.guild_banner(guild).map(Into::into),
        }
    }
}

/// "Rust Lovers Club" becomes "RLC", like a guild icon with no picture.
fn initials(name: &str) -> SharedString {
    name.split_whitespace()
        .filter_map(|word| word.chars().next())
        .take(3)
        .collect::<String>()
        .into()
}

impl Render for GuildRail {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content: Vec<AnyElement> = match &self.guilds {
            Guilds::Loading => vec![Spinner::new().into_any_element()],
            Guilds::Failed(error) => {
                let error = error.clone();
                vec![
                    div()
                        .id("guilds-failed")
                        .text_xs()
                        .text_color(cx.theme().danger)
                        .child("!")
                        .tooltip(move |window, cx| Tooltip::new(error.clone()).build(window, cx))
                        .into_any_element(),
                ]
            }
            Guilds::Loaded(guilds) => guilds
                .iter()
                .enumerate()
                .map(|(index, guild)| self.render_guild(index, guild, cx).into_any_element())
                .collect(),
        };
        div()
            .id("guild-rail")
            .w(px(72.))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .items_center()
            .gap_2()
            .py_3()
            .overflow_y_scroll()
            .bg(cx.theme().sidebar)
            .children(content)
    }
}

#[cfg(test)]
mod tests {
    use super::initials;

    #[test]
    fn initials_take_the_first_letter_of_up_to_three_words() {
        assert_eq!(initials("calvos"), "c");
        assert_eq!(initials("Rust Lovers Club Madrid"), "RLC");
        assert_eq!(initials("  "), "");
    }
}
