//! Surface and control primitives: glass sheets, floating cards, lit
//! capsules and icon buttons.

use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, tooltip::Tooltip};
use gpui_kit::*;

use crate::design::tokens::{Radius, Tokens};

/// A floating pane of glass over the window frost: the content sheet and the
/// inspector.
pub fn sheet(cx: &App) -> Div {
    let t = Tokens::get(cx);
    div()
        .bg(t.sheet)
        .rounded(t.radius(Radius::Sheet))
        .shadow(t.sheet_shadow())
        .overflow_hidden()
}

/// Anything above the sheet: popovers, the palette, the call card.
pub fn raised(cx: &App) -> Div {
    let t = Tokens::get(cx);
    div()
        .bg(t.raised)
        .rounded(t.radius(Radius::Card))
        .shadow(t.float_shadow())
}

/// The lit pill behind a selected row or segment.
pub fn capsule<E: Styled>(el: E, cx: &App) -> E {
    let t = Tokens::get(cx);
    el.bg(t.capsule).shadow(t.capsule_shadow())
}

/// Keeps a press on a control from also starting a window drag.
pub fn press_guard<E: InteractiveElement>(el: E) -> E {
    el.on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
}

/// A square, borderless icon button that lights up on hover.
pub fn icon_button(id: impl Into<ElementId>, icon: IconName, cx: &App) -> Stateful<Div> {
    let t = Tokens::get(cx);
    let (hover, ink) = (t.hover, t.ink);
    plain_button(id, icon, cx).hover(move |s| s.bg(hover).text_color(ink))
}

/// An icon button with no hover style yet, for callers that set their own.
pub fn plain_button(id: impl Into<ElementId>, icon: IconName, cx: &App) -> Stateful<Div> {
    let t = Tokens::get(cx);
    press_guard(
        div()
            .id(id)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(30.))
            .rounded(t.radius(Radius::Control))
            .text_color(t.ink_muted)
            .cursor_pointer()
            .active(move |s| s.opacity(0.75))
            .child(Icon::new(icon).size(px(16.))),
    )
}

/// Marks a button as switched on, such as a muted mic.
pub fn toggled(button: Stateful<Div>, on: bool, color: Hsla) -> Stateful<Div> {
    if on {
        button.bg(color.opacity(0.16)).text_color(color)
    } else {
        button
    }
}

/// A plain-text tooltip on any interactive element.
pub trait Tip: StatefulInteractiveElement + Sized {
    fn tip(self, text: impl Into<SharedString>) -> Self {
        let text = text.into();
        self.tooltip(move |window, cx| Tooltip::new(text.clone()).build(window, cx))
    }
}

impl<E: StatefulInteractiveElement> Tip for E {}
