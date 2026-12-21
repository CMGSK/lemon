use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

pub fn reveal(room: Pixels, shown: f32, child: impl IntoElement) -> Div {
    div()
        .flex_none()
        .w_full()
        .when(shown < 1., |frame| {
            frame.max_h(room * shown).overflow_hidden().opacity(shown)
        })
        .child(child)
}
