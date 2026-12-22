mod guild_button;
mod live;

use std::sync::Arc;

use gpui_kit::component::spinner::Spinner;
use gpui_kit::*;

use crate::prefetch::Pointing;
use crate::widgets::loadable::Loadable;
use fluxer_client::{Media, Session};
use fluxer_model::{Guild, GuildId, Permissions, UserId};
use guild_button::{Face, GuildButton};
use lemon_components::smooth_scroll::SmoothScroll;
use lemon_theme::surface::Tip as _;
use lemon_theme::tokens::hue;
use lemon_theme::tokens::{TextSize, Tokens};
use lemon_theme::window_chrome::drag_region;

pub struct GuildRail {
    session: Session,
    guilds: Loadable<Vec<GuildSelected>>,
    open: Option<Open>,
    preferred: Option<GuildId>,
    scroll: ScrollHandle,
    announced: Option<Vec<GuildId>>,
    load: Task<()>,
}

#[derive(Clone, PartialEq)]
pub struct GuildSelected {
    pub id: GuildId,
    pub features: Arc<[String]>,
    pub name: SharedString,
    pub icon: Option<SharedString>,
    pub banner: Option<SharedString>,
    pub owner_id: Option<UserId>,
    pub permissions: Option<Permissions>,
}

impl EventEmitter<GuildSelected> for GuildRail {}

pub struct GuildChanged(pub GuildSelected);

impl EventEmitter<GuildChanged> for GuildRail {}

pub struct HomeSelected;

impl EventEmitter<HomeSelected> for GuildRail {}

#[derive(PartialEq)]
enum Open {
    Home,
    Guild(GuildId),
}

impl EventEmitter<Pointing<GuildId>> for GuildRail {}

impl GuildRail {
    pub fn new(session: Session, preferred: Option<GuildId>, cx: &mut Context<Self>) -> Self {
        let mut rail = Self {
            session,
            guilds: Loadable::Loading,
            open: None,
            preferred,
            scroll: ScrollHandle::new(),
            announced: None,
            load: Task::ready(()),
        };
        rail.refresh(cx);
        rail
    }

    fn select(&mut self, guild: GuildSelected, cx: &mut Context<Self>) {
        let open = Open::Guild(guild.id);
        if self.open.as_ref() == Some(&open) {
            return;
        }
        self.open = Some(open);
        cx.emit(guild);
        cx.notify();
    }

    fn select_home(&mut self, cx: &mut Context<Self>) {
        if self.open == Some(Open::Home) {
            return;
        }
        self.mark_home(cx);
        cx.emit(HomeSelected);
    }

    pub fn mark_home(&mut self, cx: &mut Context<Self>) {
        if self.open != Some(Open::Home) {
            self.open = Some(Open::Home);
            cx.notify();
        }
    }
}

impl GuildSelected {
    fn new(guild: &Guild, media: &Media) -> Self {
        Self {
            id: guild.id,
            features: guild.features.clone().into(),
            name: guild.name.clone().into(),
            icon: media.guild_icon(guild).map(Into::into),
            banner: media.guild_banner(guild).map(Into::into),
            owner_id: guild.owner_id,
            permissions: guild.permissions,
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
                        .text_size(TextSize::Caption)
                        .text_color(Tokens::get(cx).danger)
                        .child("!")
                        .tip(error)
                        .into_any_element(),
                ]
            }
            Loadable::Loaded(guilds) => guilds
                .iter()
                .enumerate()
                .map(|(index, guild)| {
                    let selection = guild.clone();
                    let id = guild.id;
                    let hue = hue::of(&guild.id.to_string());
                    let face = Face::Guild {
                        icon: guild.icon.clone(),
                        hue,
                    };
                    GuildButton::new(("guild", index), guild.name.clone(), face)
                        .selected(self.open == Some(Open::Guild(guild.id)))
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.select(selection.clone(), cx)),
                        )
                        .on_hover(cx.listener(move |_, entered: &bool, _, cx| {
                            cx.emit(Pointing {
                                at: id,
                                entered: *entered,
                            });
                        }))
                        .into_any_element()
                })
                .collect(),
        };
        let t = Tokens::get(cx);
        div()
            .w(px(68.))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .child(
                drag_region(div().id("rail-head"))
                    .flex()
                    .flex_none()
                    .flex_col()
                    .items_center()
                    .w_full()
                    .pt(px(14.))
                    .gap(px(12.))
                    .child(
                        GuildButton::new("home", "Friends and direct messages".into(), Face::Home)
                            .selected(self.open == Some(Open::Home))
                            .on_click(cx.listener(|this, _, _, cx| this.select_home(cx))),
                    )
                    .child(div().w(px(18.)).h(px(2.)).rounded_full().bg(t.hairline)),
            )
            .child(SmoothScroll::new(
                "guild-rail-smooth",
                &self.scroll,
                div()
                    .id("guild-rail")
                    .flex()
                    .flex_col()
                    .items_center()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .gap(px(12.))
                    .pt(px(12.))
                    .pb(px(12.))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children(content),
            ))
    }
}

fn pick_initial_guild<'a>(
    guilds: &'a [GuildSelected],
    preferred: Option<&GuildId>,
) -> Option<&'a GuildSelected> {
    preferred
        .and_then(|id| guilds.iter().find(|guild| guild.id == *id))
        .or_else(|| guilds.first())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::{Context, GuildRail, GuildSelected, pick_initial_guild};
    use crate::widgets::loadable::Loadable;
    use fluxer_model::GuildId;

    impl GuildRail {
        pub(crate) fn select_for_test(&mut self, id: GuildId, cx: &mut Context<Self>) {
            self.select(guild(id.get()), cx);
        }

        pub(crate) fn select_home_for_test(&mut self, cx: &mut Context<Self>) {
            self.select_home(cx);
        }

        pub(crate) fn names_for_test(&self) -> Vec<&str> {
            match &self.guilds {
                Loadable::Loaded(guilds) => {
                    guilds.iter().map(|guild| guild.name.as_ref()).collect()
                }
                _ => Vec::new(),
            }
        }
    }

    fn guild(id: u64) -> GuildSelected {
        GuildSelected {
            id: GuildId::new(id),
            features: Arc::default(),
            name: format!("g{id}").into(),
            icon: None,
            banner: None,
            owner_id: None,
            permissions: None,
        }
    }

    #[test]
    fn restores_preferred_guild_or_falls_back_to_first() {
        let guilds = vec![guild(1), guild(2), guild(3)];
        assert_eq!(
            pick_initial_guild(&guilds, Some(&GuildId::new(2))).map(|g| g.id),
            Some(GuildId::new(2))
        );
        assert_eq!(
            pick_initial_guild(&guilds, Some(&GuildId::new(99))).map(|g| g.id),
            Some(GuildId::new(1))
        );
        assert_eq!(
            pick_initial_guild(&guilds, None).map(|g| g.id),
            Some(GuildId::new(1))
        );
        assert!(pick_initial_guild(&[], Some(&GuildId::new(1))).is_none());
    }
}
