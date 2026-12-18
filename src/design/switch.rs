//! The pill switch shared by settings rows and the sign-in screen.

use gpui_kit::*;

use crate::design::tokens::Tokens;

/// A pill toggle switch lit with the accent colour when on, with a spring-
/// animated thumb.
pub fn toggle_switch(
    id: &'static str,
    checked: bool,
    cx: &App,
    on_toggle: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let t = Tokens::get(cx);
    let track = if checked {
        t.accent
    } else {
        t.ink.opacity(0.18)
    };
    let thumb_offset = if checked { 18. } else { 0. };
    div()
        .id(id)
        .w(px(42.))
        .h(px(24.))
        .p(px(2.))
        .rounded(px(999.))
        .bg(track)
        .cursor_pointer()
        .flex()
        .items_center()
        .on_click(move |_, window, cx| on_toggle(!checked, window, cx))
        .child(
            div()
                .size(px(20.))
                .rounded(px(999.))
                .bg(white())
                .shadow(vec![BoxShadow {
                    color: black().opacity(0.24),
                    offset: point(px(0.), px(1.)),
                    blur_radius: px(3.),
                    spread_radius: px(0.),
                    inset: false,
                }])
                .with_spring(
                    (id, 0usize),
                    SpringAnimation::new(SpringConfig::new(560., 34., 1.)).to(px(thumb_offset)),
                    |thumb, offset| thumb.ml(offset),
                ),
        )
}
