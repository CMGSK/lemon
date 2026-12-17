use gpui_kit::{App, Hsla};

use crate::design::tokens::Tokens;

/// Hyperlink colour from the active theme tokens.
pub fn link_color(cx: &App) -> Hsla {
    Tokens::get(cx).link
}
