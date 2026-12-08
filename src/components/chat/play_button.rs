use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::*;

const SIZE: Pixels = px(44.);

/// A square play button centered over a video's still.
pub fn play_overlay() -> Div {
    centered(
        badge()
            .hover(|this| this.bg(black().opacity(0.8)))
            .child(Icon::new(IconName::Play).size_4().text_color(white())),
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

/// The dim square a play button or a spinner sits in.
pub fn badge() -> Div {
    div()
        .size(SIZE)
        .flex()
        .items_center()
        .justify_center()
        .bg(black().opacity(0.6))
}
