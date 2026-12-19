use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::*;

use crate::design::tokens::Tokens;

const SIZE: Pixels = px(52.);
const ICON: Pixels = px(22.);

/// A round play button centered over a video's still, that lights up in the
/// accent under the pointer.
pub fn play_overlay(cx: &App) -> Div {
    let t = Tokens::get(cx);
    let (accent, ink) = (t.accent, t.accent_ink);
    centered(
        badge()
            .hover(move |this| this.bg(accent).border_color(accent).text_color(ink))
            // The triangle's weight sits left of its box, so it reads as
            // centered a little to the right.
            .child(Icon::new(IconName::Play).size(ICON).ml(px(3.))),
    )
}

/// `badge` in the middle of the clip.
pub fn centered(badge: Div) -> Div {
    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .child(badge)
}

/// The dim disc a play button or a spinner sits in, ringed so it holds up
/// over a dark frame as well as a light one.
pub fn badge() -> Div {
    div()
        .size(SIZE)
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(black().opacity(0.55))
        .border_1()
        .border_color(white().opacity(0.18))
        .text_color(white())
        .shadow_lg()
}
