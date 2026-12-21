use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::*;

use lemon_theme::tokens::Tokens;

const SIZE: Pixels = px(52.);
const ICON: Pixels = px(22.);

pub fn play_overlay(cx: &App) -> Div {
    let t = Tokens::get(cx);
    let (accent, ink) = (t.accent, t.accent_ink);
    centered(
        badge()
            .hover(move |this| this.bg(accent).border_color(accent).text_color(ink))
            .child(Icon::new(IconName::Play).size(ICON).ml(px(3.))),
    )
}

pub fn centered(badge: Div) -> Div {
    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .child(badge)
}

pub fn badge() -> Div {
    div()
        .size(SIZE)
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(black().opacity(0.55))
        .border_1()
        .border_color(white().opacity(0.18))
        .text_color(white())
        .shadow_lg()
}
