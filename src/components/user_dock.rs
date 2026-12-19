//! The signed-in user: who you are, whether you're in voice, your mic and
//! headphone switches, and settings.

use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::*;

use crate::components::ClickHandler;
use crate::components::chat::Author;
use crate::components::context_menu::UserMenu;
use crate::components::muted_voice_cue::muted_voice_cue;
use crate::components::presence::Presence;
use crate::components::presence_avatar::PresenceAvatar;
use crate::components::profile_trigger::{ProfileHandler, opens_profile_above};
use crate::design::surface::{Tip as _, icon_button, plain_button, press_guard, toggled};
use crate::design::tokens::{BAR_HEIGHT, Radius, Tokens};
use crate::voice::VoiceSwitches;

#[derive(IntoElement)]
pub struct UserDock {
    me: Author,
    in_voice: bool,
    /// How loudly you talk while muted, 0 to 1.
    talking: f32,
    on_profile: ProfileHandler,
    on_settings: ClickHandler,
}

impl UserDock {
    pub fn new(
        me: Author,
        in_voice: bool,
        talking: f32,
        on_profile: ProfileHandler,
        on_settings: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            me,
            in_voice,
            talking,
            on_profile,
            on_settings: Box::new(on_settings),
        }
    }
}

impl RenderOnce for UserDock {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let switches = VoiceSwitches::get(cx);
        let (muted, deafened) = (switches.muted(), switches.deafened());
        let mute = switch("mute", muted, IconName::MicOff, IconName::Mic, window, cx);
        let mute = muted_voice_cue(mute, muted, self.talking, window, cx)
            .tip(if muted { "Unmute" } else { "Mute" })
            .on_click(|_, _, cx| VoiceSwitches::toggle_mute(cx));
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
                .child(Icon::new(IconName::Volume2).size(px(12.)))
                .child("In voice"),
            false => div().text_color(t.ink_faint).child("Online"),
        };
        let hover = t.hover;
        let who = press_guard(
            div()
                .id("current-user")
                .flex()
                .flex_1()
                .min_w_0()
                .h(px(42.))
                .px(px(6.))
                .items_center()
                .gap(px(8.))
                .rounded(t.radius(Radius::Control))
                .hover(move |s| s.bg(hover))
                .active(|s| s.opacity(0.85))
                .child(PresenceAvatar::new(
                    self.me.name.clone(),
                    self.me.avatar.clone(),
                    Presence::Online,
                    px(32.),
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
                                .text_size(px(13.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(t.ink)
                                .child(self.me.name.clone()),
                        )
                        .child(status.text_size(px(11.5))),
                ),
        );
        let who = opens_profile_above(who, self.me.clone(), self.on_profile);
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(2.))
            .h(px(BAR_HEIGHT))
            .pl(px(4.))
            .pr(px(10.))
            .child(UserMenu::attach(who, &self.me))
            .child(mute)
            .child(deafen)
            .child(
                icon_button("open-settings", IconName::Settings, cx)
                    .tip("Settings")
                    .on_click(self.on_settings),
            )
    }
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
    let button = plain_button(id, if off { off_icon } else { on_icon }, cx);
    toggled(button, id, off, danger, transparent_black(), window, cx)
}
