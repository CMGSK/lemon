//! What the form tells you beyond its fields: why signing in failed, and
//! small heads-ups.

use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::*;

use crate::design::tokens::Tokens;

pub(super) fn notice(message: SharedString, cx: &App) -> Div {
    let t = Tokens::get(cx);
    div()
        .flex()
        .items_start()
        .gap(px(10.))
        .px(px(12.))
        .py(px(10.))
        .rounded(px(t.control_radius().as_f32() + 3.))
        .bg(t.danger.opacity(0.14))
        .text_sm()
        .text_color(t.ink)
        .child(
            div()
                .flex_none()
                .pt(px(2.))
                .text_color(t.danger)
                .child(Icon::new(IconName::CircleAlert).size(px(15.))),
        )
        .child(div().flex_1().min_w_0().child(message))
}

/// A one-line heads-up under a field, such as Caps Lock being on.
pub(super) fn hint(icon: IconName, message: &'static str, cx: &App) -> Div {
    let t = Tokens::get(cx);
    div()
        .flex()
        .items_center()
        .gap(px(6.))
        .mt(px(-4.))
        .text_xs()
        .text_color(t.idle)
        .child(Icon::new(icon).size(px(13.)))
        .child(message)
}
