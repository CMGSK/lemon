use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::call::{Sharing, VoiceCall};
use crate::stream::share_menu;
use crate::stream::share_picker::ShareDoor;
use lemon_components::button::{IconButton, Side};
use lemon_components::control::Tone;
use lemon_theme::tokens::{Radius, Tokens};

#[derive(Clone, Copy)]
pub enum Place {
    Bar,
    Dock,
}

impl Place {
    fn size(self, button: IconButton) -> IconButton {
        match self {
            Self::Bar => button.large(),
            Self::Dock => button,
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
    cx: &App,
) -> Div {
    let on = sharing.is_some_and(|sharing| sharing != Sharing::Off);
    let label = match sharing {
        Some(Sharing::Live) => "Stop sharing",
        Some(Sharing::Starting) => "Cancel sharing",
        Some(Sharing::Off) | None => "Share screen",
    };
    let toggle = place
        .size(IconButton::new(
            "share-screen",
            IconName::ScreenShare,
            label,
        ))
        .toggled_icon(IconName::ScreenShareOff)
        .joined(Side::Left)
        .tone(Tone::Online)
        .toggled(on)
        .disabled(sharing.is_none())
        .on_click({
            let call = call.clone();
            move |_, _, cx| {
                if on {
                    call.update(cx, |call, cx| call.stop_sharing(cx));
                } else {
                    ShareDoor::open(&call, cx);
                }
            }
        });
    let toggle = match place {
        Place::Bar => toggle,
        Place::Dock => toggle.fill(),
    };
    let options = place
        .size(IconButton::new(
            "share-quality",
            IconName::ChevronDown,
            "Share options",
        ))
        .narrow()
        .joined(Side::Right);
    let t = Tokens::get(cx);
    div()
        .flex()
        .items_center()
        .rounded(t.radius(Radius::Control))
        .bg(t.capsule)
        .shadow(t.capsule_shadow())
        .when(matches!(place, Place::Dock), |split| split.flex_1())
        .child(toggle)
        .child(share_menu::popover(
            call,
            sharing,
            place.menu_anchor(),
            options,
        ))
}
