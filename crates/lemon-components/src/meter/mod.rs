use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

use lemon_theme::tokens::{TextSize, Tokens};

#[derive(IntoElement)]
pub struct Meter {
    label: SharedString,
    used: usize,
    limit: usize,
}

impl Meter {
    pub fn new(label: impl Into<SharedString>, used: usize, limit: usize) -> Self {
        Self {
            label: label.into(),
            used,
            limit,
        }
    }
}

impl RenderOnce for Meter {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Tokens::get(cx);
        let fraction = (self.used as f32 / self.limit.max(1) as f32).clamp(0., 1.);
        let color = if fraction >= 1. { t.danger } else { t.accent };
        v_flex()
            .w_full()
            .gap(px(8.))
            .child(
                h_flex()
                    .justify_between()
                    .text_size(TextSize::Body)
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(t.ink)
                            .child(self.label),
                    )
                    .child(
                        div()
                            .text_color(t.ink_muted)
                            .child(format!("{} of {} used", self.used, self.limit)),
                    ),
            )
            .child(
                div().w_full().h(px(6.)).rounded_full().bg(t.well).child(
                    div()
                        .h_full()
                        .w(relative(fraction))
                        .rounded_full()
                        .bg(color),
                ),
            )
    }
}
