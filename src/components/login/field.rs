//! Inputs grouped into one card, the focused row lit a little.

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    Icon,
    input::{Input, InputState},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::design::tokens::{Radius, Tokens};

const ROW_HEIGHT: f32 = 44.;

/// A card holding `rows`.
pub(super) fn group(rows: impl IntoIterator<Item = AnyElement>, cx: &App) -> Div {
    let t = Tokens::get(cx);
    div()
        .flex()
        .flex_col()
        .w_full()
        .rounded(t.radius(Radius::Card))
        .overflow_hidden()
        .bg(t.well)
        .shadow(vec![t.edge()])
        .children(rows)
}

/// One input row: its icon, the input, and an optional control at the end.
/// Clicking anywhere in the row focuses the input.
pub(super) fn row(
    icon: IconName,
    state: &Entity<InputState>,
    input: Input,
    end: Option<AnyElement>,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let t = Tokens::get(cx);
    let focused = state.read(cx).focus_handle(cx).is_focused(window);
    let state = state.clone();
    div()
        .flex()
        .items_center()
        .gap(px(10.))
        .h(px(ROW_HEIGHT))
        .pl(px(14.))
        .pr(px(6.))
        .when(focused, |row| row.bg(t.hover))
        .cursor_text()
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            state.update(cx, |state, cx| state.focus(window, cx));
        })
        .child(
            div()
                .flex_none()
                .text_color(if focused { t.ink } else { t.ink_faint })
                .child(Icon::new(icon).size(px(16.))),
        )
        .child(div().flex_1().min_w_0().child(input.appearance(false)))
        .children(end)
        .into_any_element()
}
