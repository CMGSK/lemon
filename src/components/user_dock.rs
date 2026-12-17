//! The signed-in user: who you are, whether you're in voice, your mic and
//! headphones while you are, and settings.

use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::components::ClickHandler;
use crate::components::chat::Author;
use crate::components::context_menu::UserMenu;
use crate::components::user_avatar::UserAvatar;
use crate::design::surface::{Tip as _, icon_button, toggled};
use crate::design::tokens::{BAR_HEIGHT, Tokens};
use crate::voice::VoiceCall;

#[derive(IntoElement)]
pub struct UserDock {
    me: Author,
    call: Option<Entity<VoiceCall>>,
    on_settings: ClickHandler,
}

impl UserDock {
    pub fn new(
        me: Author,
        call: Option<Entity<VoiceCall>>,
        on_settings: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            me,
            call,
            on_settings: Box::new(on_settings),
        }
    }
}

impl RenderOnce for UserDock {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Tokens::get(cx);
        let who = div()
            .id("current-user")
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(8.))
            .child(UserAvatar::new(self.me.name.clone(), self.me.avatar.clone()).size(px(32.)))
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
                    .when(self.call.is_some(), |who| {
                        who.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .text_size(px(11.5))
                                .text_color(t.online)
                                .child(Icon::new(IconName::Volume2).size(px(12.)))
                                .child("In voice"),
                        )
                    }),
            );
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .h(px(BAR_HEIGHT))
            .px(px(10.))
            .child(UserMenu::attach(who, &self.me))
            .when_some(self.call, |dock, call| {
                let state = call.read(cx);
                let (muted, deafened) = (state.muted(), state.deafened());
                let deafen = call.clone();
                dock.child(
                    toggled(
                        icon_button(
                            "mute",
                            if muted {
                                IconName::MicOff
                            } else {
                                IconName::Mic
                            },
                            cx,
                        ),
                        muted,
                        t.danger,
                    )
                    .tip(if muted { "Unmute" } else { "Mute" })
                    .on_click(move |_, _, cx| call.update(cx, |call, cx| call.toggle_mute(cx))),
                )
                .child(
                    toggled(
                        icon_button(
                            "deafen",
                            if deafened {
                                IconName::HeadphoneOff
                            } else {
                                IconName::Headphones
                            },
                            cx,
                        ),
                        deafened,
                        t.danger,
                    )
                    .tip(if deafened { "Undeafen" } else { "Deafen" })
                    .on_click(move |_, _, cx| deafen.update(cx, |call, cx| call.toggle_deafen(cx))),
                )
            })
            .child(
                icon_button("open-settings", IconName::Settings, cx)
                    .tip("Settings")
                    .on_click(self.on_settings),
            )
    }
}
