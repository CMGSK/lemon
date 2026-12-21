use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::*;

use crate::tokens::{Radius, Tokens};

pub fn sheet(cx: &App) -> Div {
    let t = Tokens::get(cx);
    div()
        .bg(t.sheet)
        .rounded(t.radius(Radius::Sheet))
        .shadow(t.sheet_shadow())
        .overflow_hidden()
}

pub fn raised(cx: &App) -> Div {
    let t = Tokens::get(cx);
    div()
        .bg(t.raised)
        .rounded(t.radius(Radius::Card))
        .shadow(t.float_shadow())
}

pub fn capsule<E: Styled>(el: E, cx: &App) -> E {
    let t = Tokens::get(cx);
    el.bg(t.capsule).shadow(t.capsule_shadow())
}

pub fn press_guard<E: InteractiveElement>(el: E) -> E {
    el.on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
}

pub trait Tip: StatefulInteractiveElement + Sized {
    fn tip(self, text: impl Into<SharedString>) -> Self {
        let text = text.into();
        self.tooltip(move |window, cx| Tooltip::new(text.clone()).build(window, cx))
    }
}

impl<E: StatefulInteractiveElement> Tip for E {}
