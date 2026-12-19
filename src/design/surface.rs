//! Surface and control primitives: glass sheets, floating cards, lit
//! capsules and icon buttons.

use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, tooltip::Tooltip};
use gpui_kit::*;

use crate::design::motion;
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
    icon_button_sized(id, icon, ICON_SIZE, cx)
}

/// An [`icon_button`] with a larger or smaller icon, its square growing to
/// match.
pub fn icon_button_sized(
    id: impl Into<ElementId>,
    icon: IconName,
    icon_size: f32,
    cx: &App,
) -> Stateful<Div> {
    let t = Tokens::get(cx);
    let (hover, ink) = (t.hover, t.ink);
    plain_button_sized(id, icon, icon_size, cx).hover(move |s| s.bg(hover).text_color(ink))
}

/// An icon button with no hover style yet, for callers that set their own.
pub fn plain_button(id: impl Into<ElementId>, icon: IconName, cx: &App) -> Stateful<Div> {
    plain_button_sized(id, icon, ICON_SIZE, cx)
}

/// The icon size buttons use unless they ask for another.
const ICON_SIZE: f32 = 16.;

/// A [`plain_button`] with a larger or smaller icon.
pub fn plain_button_sized(
    id: impl Into<ElementId>,
    icon: IconName,
    icon_size: f32,
    cx: &App,
) -> Stateful<Div> {
    let t = Tokens::get(cx);
    press_guard(
        div()
            .id(id)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(icon_size + 14.))
            .rounded(t.radius(Radius::Control))
            .text_color(t.ink_muted)
            .cursor_pointer()
            .active(move |s| s.opacity(0.75))
            .child(Icon::new(icon).size(px(icon_size))),
    )
}

/// Marks a button as switched on, such as a muted mic, easing the tint in
/// and out. Pass a button with no hover style: this owns it, so hovering a
/// lit button deepens its tint rather than swapping in the plain hover.
/// `rest` is the fill the button has while off, which the tint lays over.
pub fn toggled(
    button: Stateful<Div>,
    key: impl Into<ElementId>,
    on: bool,
    color: Hsla,
    rest: Hsla,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let Lit {
        fill,
        hover_fill,
        text,
        hover_text,
    } = lit(key, on, color, rest, window, cx);
    button
        .bg(fill)
        .text_color(text)
        .hover(move |s| s.bg(hover_fill).text_color(hover_text))
}

/// The colours a [`toggled`] button wears right now, for a control that
/// paints itself, such as one that stays lit while its popover is open.
pub struct Lit {
    pub fill: Hsla,
    pub hover_fill: Hsla,
    pub text: Hsla,
    pub hover_text: Hsla,
}

pub fn lit(
    key: impl Into<ElementId>,
    on: bool,
    color: Hsla,
    rest: Hsla,
    window: &mut Window,
    cx: &mut App,
) -> Lit {
    let lit = motion::fade(key, on, motion::STANDARD, window, cx);
    let t = Tokens::get(cx);
    let deep = Hsla {
        l: color.l * 0.82,
        ..color
    };
    Lit {
        fill: motion::mix(rest, color.opacity(0.16), lit),
        hover_fill: motion::mix(motion::mix(rest, t.hover, 1.), color.opacity(0.26), lit),
        text: motion::mix(t.ink_muted, color, lit),
        hover_text: motion::mix(t.ink, deep, lit),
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
