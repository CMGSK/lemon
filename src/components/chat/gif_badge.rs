use gpui_kit::*;

use crate::design::tokens::{Radius, Tokens};

/// How far the badge sits in from the media's top-left corner.
const INSET: Pixels = px(6.);

/// The "GIF" tag in the top-left corner of animated media. Goes inside the
/// media's frame, which must be `relative`.
pub fn gif_badge(cx: &App) -> Div {
    let t = Tokens::get(cx);
    div()
        .absolute()
        .top(INSET)
        .left(INSET)
        .px(px(5.))
        .py(px(1.))
        .rounded(t.radius(Radius::Chip))
        .bg(black().opacity(0.6))
        .text_color(white())
        .text_size(px(11.))
        .line_height(px(15.))
        .font_weight(FontWeight::BOLD)
        .child("GIF")
}
