use gpui_kit::assets::IconName;
use gpui_kit::component::StyledExt as _;
use gpui_kit::*;

use super::stage::{Lamp, stage};
use lemon_theme::brand;
use lemon_theme::tokens::{TextSize, Tokens};

pub fn splash(cx: &App) -> impl IntoElement {
    let t = Tokens::get(cx);
    div()
        .relative()
        .size_full()
        .bg(t.window)
        .child(stage(Lamp::Orbit, cx))
        .child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .flex_col()
                .justify_center()
                .gap(px(18.))
                .pl(px(72.))
                .child(brand::mark(40., 13., IconName::Citrus, cx))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(
                            div()
                                .text_size(TextSize::Display)
                                .font_semibold()
                                .child("Welcome back"),
                        )
                        .child(
                            div()
                                .text_size(TextSize::Label)
                                .text_color(t.ink_muted)
                                .child("Signing you in…"),
                        ),
                ),
        )
}
