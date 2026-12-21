use gpui_kit::{App, Hsla};

use lemon_theme::tokens::Tokens;

pub fn link_color(cx: &App) -> Hsla {
    Tokens::get(cx).link
}
