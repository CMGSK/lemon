//! Shared cards, rows, fields, and switches for the settings overlay, built
//! directly on Lemon's design tokens.

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    Icon, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use gpui_kit::*;

use super::FIELD_WIDTH;
use crate::design::surface::{Tip as _, icon_button};
use crate::design::tokens::{CONTROL_RADIUS, Tokens};

/// A choice inside a [`field`], as tall as a segmented picker's.
const SEGMENT: Pixels = px(26.);

/// The recessed track of the segmented pickers, at the width every settings
/// control shares, holding dropdowns, inputs and their buttons so the page
/// reads as one family of controls.
pub(super) fn field(cx: &App) -> Div {
    let t = Tokens::get(cx);
    h_flex()
        .w(FIELD_WIDTH)
        .max_w_full()
        .p(px(3.))
        .gap(px(2.))
        .items_center()
        .rounded(px(CONTROL_RADIUS + 2.))
        .bg(t.well)
        .shadow(vec![t.edge()])
}

/// A dropdown for a [`field_slot`]. Attach the menu.
pub(super) fn dropdown(id: impl Into<ElementId>, label: SharedString) -> Button {
    Button::new(id)
        .w_full()
        .h(SEGMENT)
        .px(px(10.))
        .rounded(px(CONTROL_RADIUS - 1.))
        .ghost()
        .small()
        .label(label)
        .dropdown_caret(true)
}

/// A square icon button sized to sit in a [`field`].
pub(super) fn field_button(id: impl Into<ElementId>, icon: IconName, cx: &App) -> Stateful<Div> {
    icon_button(id, icon, cx)
        .size(SEGMENT)
        .rounded(px(CONTROL_RADIUS - 1.))
}

/// The rest of a [`field`], for its dropdown or input.
pub(super) fn field_slot() -> Div {
    div().flex_1().min_w_0()
}

/// A grouped rounded card with an optional quiet label above it and hairline
/// dividers between its rows.
pub(super) fn section(title: Option<&'static str>, rows: Vec<AnyElement>, cx: &App) -> AnyElement {
    let t = Tokens::get(cx);
    let card_bg = if t.is_dark() {
        t.ink.opacity(0.035)
    } else {
        t.ink.opacity(0.03)
    };
    let hairline = t.hairline;
    let mut card = v_flex()
        .w_full()
        .rounded(t.card_radius())
        .bg(card_bg)
        .shadow(vec![t.edge()]);
    for (index, item) in rows.into_iter().enumerate() {
        if index > 0 {
            card = card.child(div().h(px(1.)).mx(px(18.)).bg(hairline));
        }
        card = card.child(item);
    }
    v_flex()
        .w_full()
        .gap(px(8.))
        .children(title.map(|label| {
            div()
                .px(px(4.))
                .text_size(px(12.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(t.ink_faint)
                .child(label)
        }))
        .child(card)
        .into_any_element()
}

/// One setting row inside a card: label and optional description on the left,
/// control (and optional reset icon) on the right.
pub(super) fn row(
    label: impl Into<SharedString>,
    description: Option<&'static str>,
    control: impl IntoElement,
    cx: &App,
) -> Div {
    let t = Tokens::get(cx);
    let label = label.into();
    h_flex()
        .w_full()
        .min_h(px(56.))
        .px(px(18.))
        .py(px(12.))
        .gap(px(20.))
        .items_center()
        .justify_between()
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(2.))
                .child(
                    div()
                        .text_size(px(14.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(t.ink)
                        .child(label),
                )
                .children(description.map(|text| {
                    div()
                        .text_size(px(12.5))
                        .line_height(px(17.))
                        .text_color(t.ink_muted)
                        .child(text)
                })),
        )
        .child(
            h_flex()
                .flex_none()
                .items_center()
                .gap(px(8.))
                .child(control),
        )
}

/// Quiet reset button placed beside a control when its value differs from the
/// default.
pub(super) fn reset_button(
    id: impl Into<ElementId>,
    visible: bool,
    cx: &App,
    on_reset: impl Fn(&mut Window, &mut App) + 'static,
) -> Option<AnyElement> {
    if !visible {
        return None;
    }
    let t = Tokens::get(cx);
    let (hover, ink) = (t.hover, t.ink);
    Some(
        div()
            .id(id)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(26.))
            .rounded(px(CONTROL_RADIUS - 2.))
            .text_color(t.ink_faint)
            .cursor_pointer()
            .hover(move |s| s.bg(hover).text_color(ink))
            .active(|s| s.opacity(0.75))
            .tip("Reset to default")
            .on_click(move |_, window, cx| on_reset(window, cx))
            .child(Icon::new(IconName::RotateCcw).size(px(13.)))
            .into_any_element(),
    )
}

/// Matches a lowercase `query` against a row's searchable terms.
pub(super) fn matches_query(query: &str, terms: &[&str]) -> bool {
    if query.is_empty() {
        return true;
    }
    terms
        .iter()
        .any(|term| term.to_ascii_lowercase().contains(query))
}
