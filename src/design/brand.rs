//! Lemon's citrus mark, lit like the fruit: the rail's home tile and the
//! sign-in badge.

use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::*;

use crate::design::tokens::Tokens;

/// A citrus tile `size` across with corners of `radius`, carrying `icon`.
pub fn mark(size: f32, radius: f32, icon: IconName, cx: &App) -> Div {
    let t = Tokens::get(cx);
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(size))
        .rounded(px(radius))
        .bg(linear_gradient(
            160.,
            linear_color_stop(hsla(54. / 360., 1., 0.68, 1.), 0.),
            linear_color_stop(hsla(40. / 360., 1., 0.54, 1.), 1.),
        ))
        .shadow(vec![
            t.bevel(),
            BoxShadow {
                color: t.accent.opacity(if t.is_dark() { 0.35 } else { 0.45 }),
                offset: point(px(0.), px(size * 0.1)),
                blur_radius: px(size / 3.),
                spread_radius: px(-size * 0.1),
                inset: false,
            },
        ])
        .text_color(hsla(45. / 360., 0.70, 0.08, 1.))
        .child(Icon::new(icon).size(px(size * 0.52)))
}
