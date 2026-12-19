//! Share screen and its quality as one split capsule: the wide half starts
//! and stops sharing, the chevron opens the share menu above it. Only the
//! share half lights up while live; the chevron stays a plain segment.

use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, Selectable};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::components::share_menu;
use crate::design::surface::{self, Tip as _, plain_button, toggled};
use crate::design::tokens::{Radius, Tokens};
use crate::voice::{Sharing, VoiceCall};

/// The halves paint only their tint and hover: the capsule under them
/// carries the resting fill once, as the well and capsule fills are
/// see-through and would darken where they stack.
const CLEAR: Hsla = Hsla {
    h: 0.,
    s: 0.,
    l: 0.,
    a: 0.,
};

/// Where the capsule sits, which sets its size and the fill it rests on.
#[derive(Clone, Copy)]
pub enum Place {
    /// The call bar under a call: square, on a well.
    Bar,
    /// The voice card in the dock: one of its equal-width tiles.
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

/// `sharing` is `None` while the call is not live, which can't share yet.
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

/// The chevron half, which the share menu holds pressed while it is open.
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
