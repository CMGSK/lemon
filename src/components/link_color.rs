use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{App, Hsla, hsla};

/// Fluxer's `--text-link`.
pub fn link_color(cx: &App) -> Hsla {
    let lightness = match cx.theme().is_dark() {
        true => 0.70,
        false => 0.40,
    };
    hsla(210. / 360., 1., lightness, 1.)
}
