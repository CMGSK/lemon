mod guild_button;

use std::sync::Arc;

use gpui_kit::component::spinner::Spinner;
use gpui_kit::*;

use crate::api::{Guild, GuildId, Media, Session, UserId, parse_permissions};
use crate::components::loadable::Loadable;
use crate::components::smooth_scroll::SmoothScroll;
use crate::design::hue;
use crate::design::surface::Tip as _;
use crate::design::tokens::Tokens;
use crate::design::window_chrome::drag_region;
use crate::prefetch::Pointing;
use crate::runtime::spawn_request;
use guild_button::{Face, GuildButton};

pub struct GuildRail {
    guilds: Loadable<Vec<GuildSelected>>,
    open: Option<Open>,
    scroll: ScrollHandle,
    _load: Task<()>,
}

#[derive(Clone)]
pub struct GuildSelected {
    pub id: GuildId,
    pub features: Arc<[String]>,
    pub name: SharedString,
    pub icon: Option<SharedString>,
    pub banner: Option<SharedString>,
    pub owner_id: Option<UserId>,
    pub permissions: Option<u64>,
}

impl EventEmitter<GuildSelected> for GuildRail {}

/// The lemon was clicked: show friends and direct messages.
pub struct HomeSelected;

impl EventEmitter<HomeSelected> for GuildRail {}

/// What the rail has open.
#[derive(PartialEq)]
enum Open {
    Home,
    Guild(GuildId),
}

impl EventEmitter<Pointing<GuildId>> for GuildRail {}

impl GuildRail {
    pub fn new(
        session: Session,
        preferred: Option<GuildId>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Self {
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
                if this.open.is_none()
                    && let Loadable::Loaded(guilds) = &this.guilds
                    && let Some(initial) = pick_initial_guild(guilds, preferred.as_ref()).cloned()
                {
                    this.select(initial, cx);
                }
                cx.notify();
            },
        );
        Self {
            guilds: Loadable::Loading,
            open: None,
            scroll: ScrollHandle::new(),
            _load: load,
        }
    }

    fn select(&mut self, guild: GuildSelected, cx: &mut Context<Self>) {
        let open = Open::Guild(guild.id.clone());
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
            id: guild.id.clone(),
            features: guild.features.clone().into(),
            name: guild.name.clone().into(),
            icon: media.guild_icon(guild).map(Into::into),
            banner: media.guild_banner(guild).map(Into::into),
            owner_id: guild.owner_id.clone(),
            permissions: parse_permissions(guild.permissions.as_deref()),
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
                    let id = guild.id.clone();
                    let hue = hue::of(guild.id.as_str());
                    let face = Face::Guild {
                        icon: guild.icon.clone(),
                        hue,
                    };
                    GuildButton::new(("guild", index), guild.name.clone(), face)
                        .selected(self.open == Some(Open::Guild(guild.id.clone())))
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.select(selection.clone(), cx)),
                        )
                        .on_hover(cx.listener(move |_, entered: &bool, _, cx| {
                            cx.emit(Pointing {
                                at: id.clone(),
                                entered: *entered,
                            })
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

    use super::{GuildSelected, pick_initial_guild};
    use crate::api::GuildId;

    fn guild(id: &str) -> GuildSelected {
        GuildSelected {
            id: GuildId::new(id),
            features: Arc::default(),
            name: id.to_owned().into(),
            icon: None,
            banner: None,
            owner_id: None,
            permissions: None,
        }
    }

    #[test]
    fn restores_preferred_guild_or_falls_back_to_first() {
        let guilds = vec![guild("g1"), guild("g2"), guild("g3")];
        assert_eq!(
            pick_initial_guild(&guilds, Some(&GuildId::new("g2"))).map(|g| g.id.as_str()),
            Some("g2")
        );
        assert_eq!(
            pick_initial_guild(&guilds, Some(&GuildId::new("missing"))).map(|g| g.id.as_str()),
            Some("g1")
        );
        assert_eq!(
            pick_initial_guild(&guilds, None).map(|g| g.id.as_str()),
            Some("g1")
        );
        assert!(pick_initial_guild(&[], Some(&GuildId::new("g1"))).is_none());
    }
}
