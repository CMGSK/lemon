mod guild_button;

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, spinner::Spinner, tooltip::Tooltip};
use gpui_kit::*;

use crate::api::{Guild, GuildId, Media, Session};
use crate::components::loadable::Loadable;
use crate::runtime::spawn_request;
use guild_button::GuildButton;

pub struct GuildRail {
    guilds: Loadable<Vec<GuildSelected>>,
    selected: Option<GuildId>,
    home_selected: bool,
    _load: Task<()>,
}

#[derive(Clone)]
pub struct GuildSelected {
    pub id: GuildId,
    pub features: Vec<String>,
    pub name: SharedString,
    pub icon: Option<SharedString>,
    pub banner: Option<SharedString>,
}

impl EventEmitter<GuildSelected> for GuildRail {}

pub struct HomeSelected;

impl EventEmitter<HomeSelected> for GuildRail {}

impl GuildRail {
    pub fn new(session: Session, window: &Window, cx: &mut Context<Self>) -> Self {
        let media = session.media().clone();
        let load = spawn_request(
            window,
            cx,
            async move { session.guilds().await },
            move |this, result, _, cx| {
                let guilds = result.map(|guilds| {
                    guilds
                        .iter()
                        .map(|guild| GuildSelected::new(guild, &media))
                        .collect::<Vec<_>>()
                });
                this.guilds = guilds.into();
                if !this.home_selected
                    && let Loadable::Loaded(guilds) = &this.guilds
                    && let Some(first) = guilds.first().cloned()
                {
                    this.select(first, cx);
                }
                cx.notify();
            },
        );
        Self {
            guilds: Loadable::Loading,
            selected: None,
            home_selected: false,
            _load: load,
        }
    }

    fn select(&mut self, guild: GuildSelected, cx: &mut Context<Self>) {
        if self.selected.as_ref() == Some(&guild.id) {
            return;
        }
        self.selected = Some(guild.id.clone());
        self.home_selected = false;
        cx.emit(guild);
        cx.notify();
    }

    fn select_home(&mut self, cx: &mut Context<Self>) {
        self.selected = None;
        self.home_selected = true;
        cx.emit(HomeSelected);
        cx.notify();
    }
}

impl GuildSelected {
    fn new(guild: &Guild, media: &Media) -> Self {
        Self {
            id: guild.id.clone(),
            features: guild.features.clone(),
            name: guild.name.clone().into(),
            icon: media.guild_icon(guild).map(Into::into),
            banner: media.guild_banner(guild).map(Into::into),
        }
    }
}

impl Render for GuildRail {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content: Vec<AnyElement> = match &self.guilds {
            Loadable::Loading => vec![Spinner::new().into_any_element()],
            Loadable::Failed(error) => {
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
            Loadable::Loaded(guilds) => guilds
                .iter()
                .enumerate()
                .map(|(index, guild)| {
                    let selection = guild.clone();
                    GuildButton::new(index, guild.name.clone(), guild.icon.clone())
                        .selected(self.selected.as_ref() == Some(&guild.id))
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.select(selection.clone(), cx)),
                        )
                        .into_any_element()
                })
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
            .bg(cx.theme().sidebar)
            .child(
                GuildButton::new("home", "Friends and direct messages".into(), None)
                    .symbol(IconName::MessageCircle)
                    .selected(self.home_selected)
                    .on_click(cx.listener(|this, _, _, cx| this.select_home(cx))),
            )
            .child(div().w_8().h_px().flex_none().bg(cx.theme().sidebar_border))
            .child(
                div()
                    .id("guild-tiles")
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_2()
                    .overflow_y_scroll()
                    .children(content),
            )
    }
}
