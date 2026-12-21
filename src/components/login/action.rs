//! The form's buttons, drawn like the app's own controls: the accent lit
//! like a switched-on toggle, a lit capsule like a picked segment, and a
//! quiet text link.

use gpui_kit::*;

use lemon_theme::controls::button;
use lemon_theme::surface::press_guard;
use lemon_theme::tokens::{Radius, Tokens};

/// The form's one main action, full width. While `busy` it shows a spinner
/// beside the label and stops reacting to the pointer.
pub(super) fn primary(
    id: &'static str,
    label: &'static str,
    busy: bool,
    cx: &App,
) -> Stateful<Div> {
    let btn = if busy {
        button::primary_busy(id, label, cx)
    } else {
        button::primary(id, label, cx)
    };
    btn.w_full()
        .h(px(40.))
        .rounded(Tokens::get(cx).radius(Radius::Control))
        .text_size(px(14.))
}

/// A small lit capsule that sits at the end of a field row.
pub(super) fn segment(id: &'static str, label: &'static str, cx: &App) -> Stateful<Div> {
    button::raised(id, label, cx)
        .h(px(28.))
        .px(px(12.))
        .rounded(Tokens::get(cx).radius(Radius::Control))
        .text_size(px(13.))
}

/// A borderless text button for side paths such as a forgotten password.
pub(super) fn link(id: &'static str, label: &'static str, cx: &App) -> Stateful<Div> {
    let t = Tokens::get(cx);
    let ink = t.ink;
    press_guard(
        div()
            .id(id)
            .self_center()
            .px(px(10.))
            .py(px(6.))
            .rounded(t.radius(Radius::Control))
            .text_sm()
            .text_color(t.ink_muted)
            .cursor_pointer()
            .hover(move |s| s.text_color(ink))
            .child(label),
    )
}
