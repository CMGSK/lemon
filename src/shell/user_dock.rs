//! The signed-in user: who you are, whether you're in voice, your mic and
//! headphone switches, and settings.

use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::*;

use crate::call::VoiceSwitches;
use crate::call::mute_button::MuteButton;
use crate::chat::Author;
use crate::context_menu::UserMenu;
use crate::members::profile_trigger::{ProfileHandler, opens_profile_above};
use crate::widgets::ClickHandler;
use crate::widgets::presence_avatar::PresenceAvatar;
use lemon_state::Presence;
use lemon_theme::surface::{Tip as _, icon_button_sized, plain_button_sized, press_guard, toggled};
use lemon_theme::tokens::{BAR_HEIGHT, Radius, Tokens};

const CONTROL_ICON_SIZE: f32 = 18.;

#[derive(IntoElement)]
pub struct UserDock {
    me: Author,
    in_voice: bool,
    mute: Entity<MuteButton>,
    on_profile: ProfileHandler,
    on_settings: ClickHandler,
}

impl UserDock {
    pub fn new(
        me: Author,
        in_voice: bool,
        mute: Entity<MuteButton>,
        on_profile: ProfileHandler,
        on_settings: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            me,
            in_voice,
            mute,
            on_profile,
            on_settings: Box::new(on_settings),
        }
    }
}

impl RenderOnce for UserDock {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let switches = VoiceSwitches::get(cx);
        let deafened = switches.deafened();
        let deafen = switch(
            "deafen",
            deafened,
            IconName::HeadphoneOff,
            IconName::Headphones,
            window,
            cx,
        )
        .tip(if deafened { "Undeafen" } else { "Deafen" })
        .on_click(|_, _, cx| VoiceSwitches::toggle_deafen(cx));
        let t = Tokens::get(cx);
        let status = match self.in_voice {
            true => div()
                .flex()
                .items_center()
                .gap(px(4.))
                .text_color(t.online)
                .min_w_0()
                .child(Icon::new(IconName::Volume2).size(px(14.)).flex_none())
                .child(div().truncate().child("In voice")),
            false => div().truncate().text_color(t.ink_faint).child("Online"),
        };
        let hover = t.hover;
        let who = press_guard(
            div()
                .id("current-user")
                .flex()
                .flex_1()
                .min_w_0()
                .h(px(46.))
                .px(px(5.))
                .items_center()
                .gap(px(8.))
                .rounded(t.radius(Radius::Control))
                .hover(move |s| s.bg(hover))
                .active(|s| s.opacity(0.85))
                .child(PresenceAvatar::new(
                    self.me.name.clone(),
                    self.me.avatar.clone(),
                    Presence::Online,
                    px(36.),
                    t.bar(),
                ))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .child(
                            div()
                                .truncate()
                                .text_size(px(14.5))
                                .line_height(px(21.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(t.ink)
                                .child(self.me.name.clone()),
                        )
                        .child(
                            status
                                .debug_selector(|| "dock-status".to_owned())
                                .text_size(px(12.5))
                                .line_height(px(18.)),
                        ),
                ),
        );
        let who = opens_profile_above(who, self.me.clone(), self.on_profile);
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(2.))
            .h(px(BAR_HEIGHT + 4.))
            .pl(px(2.))
            .pr(px(6.))
            .child(UserMenu::attach(who, &self.me))
            .child(self.mute)
            .child(deafen)
            .child(
                icon_button_sized("open-settings", IconName::Settings, CONTROL_ICON_SIZE, cx)
                    .tip("Settings")
                    .on_click(self.on_settings),
            )
    }
}

/// The mute switch in the dock's style, for [`MuteButton`].
pub(crate) fn mute_look(muted: bool, window: &mut Window, cx: &mut App) -> Stateful<Div> {
    switch("mute", muted, IconName::MicOff, IconName::Mic, window, cx)
}

/// A mic or headphone switch: tinted red while it cuts you off.
fn switch(
    id: &'static str,
    off: bool,
    off_icon: IconName,
    on_icon: IconName,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let danger = Tokens::get(cx).danger;
    let button = plain_button_sized(
        id,
        if off { off_icon } else { on_icon },
        CONTROL_ICON_SIZE,
        cx,
    );
    toggled(button, id, off, danger, transparent_black(), window, cx)
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use gpui_kit::base::Root;
    use gpui_kit::{
        AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _,
        TestAppContext, Window, div, px,
    };

    use super::UserDock;
    use crate::call::mute_button::MuteButton;
    use crate::chat::Author;
    use crate::settings::AppSettings;
    use fluxer_model::UserId;
    use lemon_theme::tokens::SIDEBAR_MIN_WIDTH as MIN_WIDTH;

    struct Narrow {
        in_voice: bool,
        mute: Entity<MuteButton>,
    }

    impl Render for Narrow {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let me = Author {
                id: UserId::new(1),
                name: "Someone with a long name".into(),
                avatar: None,
            };
            div().w(px(MIN_WIDTH as f32)).child(UserDock::new(
                me,
                self.in_voice,
                self.mute.clone(),
                Rc::new(|_, _| {}),
                |_, _, _| {},
            ))
        }
    }

    fn status_height(in_voice: bool, cx: &mut TestAppContext) -> f32 {
        cx.update(|cx| {
            gpui_kit::init(cx);
            AppSettings::default().install(cx);
        });
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| Narrow {
                in_voice,
                mute: cx.new(|cx| MuteButton::new(super::mute_look, None, cx)),
            });
            Root::new(view, window, cx)
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        f32::from(cx.debug_bounds("dock-status").unwrap().size.height)
    }

    #[gpui_kit::test]
    fn online_stays_on_one_line_in_the_narrowest_sidebar(cx: &mut TestAppContext) {
        assert!(status_height(false, cx) < 20.);
    }

    #[gpui_kit::test]
    fn in_voice_stays_on_one_line_in_the_narrowest_sidebar(cx: &mut TestAppContext) {
        assert!(status_height(true, cx) < 20.);
    }
}
