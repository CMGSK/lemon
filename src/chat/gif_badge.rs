use gpui_kit::*;

use lemon_components::badge::Badge;

const INSET: Pixels = px(6.);

// The parent must be `relative`.
pub fn gif_badge() -> Div {
    div()
        .absolute()
        .top(INSET)
        .left(INSET)
        .child(Badge::over_media("GIF"))
}
