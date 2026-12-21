use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, Selectable};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::call::{Sharing, VoiceCall};
use crate::stream::share_menu;
use lemon_theme::surface::{self, Tip as _, plain_button, toggled};
use lemon_theme::tokens::{Radius, Tokens};

const CLEAR: Hsla = Hsla {
    h: 0.,
    s: 0.,
    l: 0.,
    a: 0.,
};

#[derive(Clone, Copy)]
pub enum Place {
    Bar,
    Dock,
}

impl Place {
    fn height(self) -> f32 {
        match self {
            Self::Bar => 36.,
            Self::Dock => 30.,
        }
    }

    fn chevron_width(self) -> f32 {
        match self {
            Self::Bar => 24.,
            Self::Dock => 26.,
        }
    }

    fn rest(self, cx: &App) -> Hsla {
        let t = Tokens::get(cx);
        match self {
            Self::Bar => t.well,
            Self::Dock => t.capsule,
        }
    }

    fn menu_anchor(self) -> Anchor {
        match self {
            Self::Bar => Anchor::BottomCenter,
            Self::Dock => Anchor::BottomRight,
        }
    }
}

pub fn share_split(
    call: &Entity<VoiceCall>,
    sharing: Option<Sharing>,
    place: Place,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let on = sharing.is_some_and(|sharing| sharing != Sharing::Off);
    let ready = sharing.is_some();
    let rest = place.rest(cx);
    let online = Tokens::get(cx).online;
    let toggle = plain_button(
        "share-screen",
        if on {
            IconName::ScreenShareOff
        } else {
            IconName::ScreenShare
        },
        cx,
    );
    let toggle = toggled(toggle, "share-screen", on, online, CLEAR, window, cx);
    let t = Tokens::get(cx);
    let r = t.radius(Radius::Control);
    let toggle = toggle
        .h(px(place.height()))
        .rounded(px(0.))
        .rounded_l(r)
        .map(|toggle| match place {
            Place::Bar => toggle.w(px(place.height())),
            Place::Dock => toggle.flex_1(),
        })
        .tip(match sharing {
            Some(Sharing::Live) => "Stop sharing",
            Some(Sharing::Starting) => "Cancel sharing",
            _ => "Share screen",
        })
        .when(!ready, |toggle| toggle.opacity(0.45).cursor_default())
        .when(ready, |toggle| {
            let call = call.clone();
            toggle.on_click(move |_, _, cx| {
                call.update(cx, |call, cx| {
                    if on {
                        call.stop_sharing(cx);
                    } else {
                        call.share(cx);
                    }
                });
            })
        });
    let chevron = Chevron { open: false, place };
    div()
        .flex()
        .items_center()
        .h(px(place.height()))
        .rounded(r)
        .bg(rest)
        .when(matches!(place, Place::Dock), |split| {
            split.flex_1().shadow(t.capsule_shadow())
        })
        .child(toggle)
        .child(share_menu::popover(
            call,
            sharing,
            place.menu_anchor(),
            chevron,
        ))
}

#[derive(IntoElement)]
struct Chevron {
    open: bool,
    place: Place,
}

impl Selectable for Chevron {
    fn selected(mut self, selected: bool) -> Self {
        self.open = selected;
        self
    }

    fn is_selected(&self) -> bool {
        self.open
    }
}

impl RenderOnce for Chevron {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Tokens::get(cx);
        let (hover, ink) = (t.hover, t.ink);
        let (fill, text) = match self.open {
            true => (hover, ink),
            false => (CLEAR, t.ink_muted),
        };
        surface::press_guard(
            div()
                .id("share-quality")
                .flex()
                .items_center()
                .justify_center()
                .w(px(self.place.chevron_width()))
                .h(px(self.place.height()))
                .rounded_r(t.radius(Radius::Control))
                .bg(fill)
                .text_color(text)
                .cursor_pointer()
                .hover(move |s| s.bg(hover).text_color(ink))
                .when(!self.open, |chevron| chevron.tip("Share options"))
                .child(Icon::new(IconName::ChevronDown).size(px(12.))),
        )
    }
}
