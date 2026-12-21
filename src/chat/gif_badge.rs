use gpui_kit::*;

use lemon_theme::tokens::{Radius, Tokens};

const INSET: Pixels = px(6.);

// The parent must be `relative`.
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
