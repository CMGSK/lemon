//! The day stamp between messages from different days.

use gpui_kit::*;

use crate::design::surface::capsule;
use crate::design::tokens::Tokens;

/// A centered day label riding on a rule that fades out toward the edges.
#[derive(IntoElement)]
pub struct DayDivider {
    label: SharedString,
}

impl DayDivider {
    pub fn new(label: SharedString) -> Self {
        Self { label }
    }
}

impl RenderOnce for DayDivider {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Tokens::get(cx);
        let (clear, line) = (t.hairline.opacity(0.), t.ink.opacity(0.12));
        let rule = move |angle: f32| {
            div().flex_1().h(px(1.)).bg(linear_gradient(
                angle,
                linear_color_stop(clear, 0.),
                linear_color_stop(line, 1.),
            ))
        };
        div()
            .flex()
            .items_center()
            .gap_3()
            .px(px(28.))
            .pt(px(18.))
            .pb(px(4.))
            .child(rule(90.))
            .child(
                capsule(div(), cx)
                    .px(px(10.))
                    .py(px(3.))
                    .rounded(t.radius(999.))
                    .text_size(px(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(t.ink_muted)
                    .child(self.label),
            )
            .child(rule(270.))
    }
}
