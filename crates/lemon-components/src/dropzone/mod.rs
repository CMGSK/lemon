use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::*;

use crate::button::Button;
use lemon_theme::tokens::{Radius, TextSize, Tokens};

#[derive(IntoElement)]
pub struct Dropzone {
    id: ElementId,
    title: SharedString,
    detail: SharedString,
    action: Button,
}

impl Dropzone {
    pub fn new(
        id: impl Into<ElementId>,
        title: impl Into<SharedString>,
        detail: impl Into<SharedString>,
        action: Button,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            detail: detail.into(),
            action,
        }
    }
}

impl RenderOnce for Dropzone {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Tokens::get(cx);
        let accent = t.accent;
        h_flex()
            .id(self.id)
            .w_full()
            .p(px(14.))
            .gap(px(12.))
            .items_center()
            .rounded(t.radius(Radius::Control))
            .border_1()
            .border_dashed()
            .border_color(t.ink.opacity(0.16))
            .bg(t.well.opacity(t.well.a * 0.5))
            .drag_over::<ExternalPaths>(move |style, _, _, _| {
                style.border_color(accent).bg(accent.opacity(0.08))
            })
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(36.))
                    .rounded(t.radius(Radius::Control))
                    .bg(t.accent_wash)
                    .text_color(t.accent_text)
                    .child(Icon::new(IconName::Upload).size(px(18.))),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(TextSize::Label)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(t.ink)
                            .child(self.title),
                    )
                    .child(
                        div()
                            .text_size(TextSize::Caption)
                            .line_height(px(17.))
                            .text_color(t.ink_muted)
                            .child(self.detail),
                    ),
            )
            .child(self.action)
    }
}
