use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

use crate::chat::BODY_TEXT;
use crate::chat::reaction_bar::{CHIP_HEIGHT, GLYPH};
use lemon_theme::tokens::{Radius, TextSize, Tokens};

pub(super) fn strip(source: Option<ImageSource>, window: &Window, cx: &App) -> Div {
    let t = Tokens::get(cx);
    let picture = |size: Pixels| {
        div().size(size).flex_none().children(
            source
                .clone()
                .map(|source| img(source).size_full().object_fit(ObjectFit::Contain)),
        )
    };
    let reaction = h_flex()
        .flex_none()
        .h(CHIP_HEIGHT)
        .pl(px(8.))
        .pr(px(10.))
        .gap(px(6.))
        .items_center()
        .rounded(t.pill(CHIP_HEIGHT))
        .bg(t.accent.opacity(0.16))
        .border_1()
        .border_color(t.accent.opacity(0.55))
        .child(picture(GLYPH))
        .child(
            div()
                .text_size(TextSize::Body)
                .text_color(t.accent_text)
                .child("1"),
        );
    let message = h_flex()
        .gap(px(4.))
        .items_center()
        .text_size(BODY_TEXT)
        .text_color(t.ink)
        .child("Looks like")
        .child(picture(BODY_TEXT * 1.5));
    let jumbo = picture(window.rem_size() * 3.);

    let item = |content: AnyElement, label: &'static str| {
        v_flex()
            .gap(px(6.))
            .child(h_flex().h(px(48.)).items_end().child(content))
            .child(
                div()
                    .text_size(TextSize::Micro)
                    .text_color(t.ink_faint)
                    .child(label),
            )
    };
    h_flex()
        .gap(px(28.))
        .px(px(14.))
        .py(px(10.))
        .rounded(t.radius(Radius::Control))
        .bg(t.well)
        .child(item(reaction.into_any_element(), "Reaction"))
        .child(item(message.into_any_element(), "In a message"))
        .child(item(jumbo.into_any_element(), "Jumbo"))
}
