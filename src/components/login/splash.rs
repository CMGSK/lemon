//! What shows while a saved session signs back in: the sign-in lemon with
//! a light circling it, and a line saying what's happening where the form
//! would be.

use gpui_kit::assets::IconName;
use gpui_kit::component::StyledExt as _;
use gpui_kit::*;

use super::stage::{Lamp, stage};
use crate::design::brand;
use crate::design::tokens::Tokens;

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
                        .child(div().text_2xl().font_semibold().child("Welcome back"))
                        .child(
                            div()
                                .text_sm()
                                .text_color(t.ink_muted)
                                .child("Signing you in…"),
                        ),
                ),
        )
}
