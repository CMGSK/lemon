mod guild_button;

use gpui_kit::component::{ActiveTheme as _, spinner::Spinner, tooltip::Tooltip};
use gpui_kit::*;

use crate::api::{AttachmentLimits, Guild, GuildId, Session};
use crate::components::loadable::Loadable;
use crate::runtime::spawn_request;
use guild_button::GuildButton;

pub struct GuildRail {
    guilds: Loadable<Vec<GuildSelected>>,
    selected: Option<GuildId>,
    _load: Task<()>,
}

#[derive(Clone)]
pub struct GuildSelected {
    pub id: GuildId,
    pub name: SharedString,
    pub icon: Option<SharedString>,
    pub banner: Option<SharedString>,
    pub attachment_limits: AttachmentLimits,
}

impl EventEmitter<GuildSelected> for GuildRail {}

impl GuildRail {
    pub fn new(session: Session, window: &Window, cx: &mut Context<Self>) -> Self {
        let request_session = session.clone();
        let load = spawn_request(
            window,
            cx,
            async move { request_session.guilds().await },
            move |this, result, _, cx| {
                let guilds = result.map(|guilds| {
                    guilds
                        .iter()
                        .map(|guild| GuildSelected::new(guild, &session))
                        .collect::<Vec<_>>()
                });
                this.guilds = guilds.into();
                if let Loadable::Loaded(guilds) = &this.guilds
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
}

impl GuildSelected {
    fn new(guild: &Guild, session: &Session) -> Self {
        let media = session.media();
        Self {
            id: guild.id.clone(),
            name: guild.name.clone().into(),
            icon: media.guild_icon(guild).map(Into::into),
            banner: media.guild_banner(guild).map(Into::into),
            attachment_limits: session.attachment_limits(Some(guild)),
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
            .overflow_y_scroll()
            .bg(cx.theme().sidebar)
            .children(content)
    }
}
