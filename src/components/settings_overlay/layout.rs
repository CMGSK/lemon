//! Shared cards, rows, segmented controls, and switches for the settings
//! overlay, built directly on Lemon's design tokens.

use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::design::surface::{Tip as _, capsule};
use crate::design::tokens::{CONTROL_RADIUS, Tokens};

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
            .rounded(t.radius(CONTROL_RADIUS - 2.))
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

/// A segmented pill selector (`Light | Dark`), with a recessed track and a lit
/// capsule on the active choice.
pub(super) fn segmented<T: Copy + PartialEq + 'static>(
    id: &'static str,
    options: &[(T, &'static str)],
    selected: T,
    cx: &App,
    on_select: impl Fn(T, &mut Window, &mut App) + Clone + 'static,
) -> impl IntoElement {
    let t = Tokens::get(cx);
    let (ink, muted) = (t.ink, t.ink_muted);
    let seg_r = t.radius(CONTROL_RADIUS - 1.);
    h_flex()
        .p(px(3.))
        .gap(px(2.))
        .rounded(t.radius(CONTROL_RADIUS + 2.))
        .bg(t.well)
        .shadow(vec![t.edge()])
        .children(
            options
                .iter()
                .enumerate()
                .map(move |(index, &(value, label))| {
                    let active = value == selected;
                    let on_select = on_select.clone();
                    div()
                        .id((id, index))
                        .h(px(26.))
                        .px(px(12.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(seg_r)
                        .text_size(px(13.))
                        .cursor_pointer()
                        .map(|seg| {
                            if active {
                                capsule(seg, cx)
                                    .text_color(ink)
                                    .font_weight(FontWeight::MEDIUM)
                            } else {
                                seg.text_color(muted).hover(move |s| s.text_color(ink))
                            }
                        })
                        .on_click(move |_, window, cx| on_select(value, window, cx))
                        .child(label)
                }),
        )
}

/// A pill toggle switch lit with the accent colour when on, with a spring-
/// animated thumb.
pub(super) fn toggle_switch(
    id: &'static str,
    checked: bool,
    cx: &App,
    on_toggle: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let t = Tokens::get(cx);
    let track = if checked {
        t.accent
    } else {
        t.ink.opacity(0.18)
    };
    let thumb_offset = if checked { 18. } else { 0. };
    div()
        .id(id)
        .w(px(42.))
        .h(px(24.))
        .p(px(2.))
        .rounded(t.radius(999.))
        .bg(track)
        .cursor_pointer()
        .flex()
        .items_center()
        .on_click(move |_, window, cx| on_toggle(!checked, window, cx))
        .child(
            div()
                .size(px(20.))
                .rounded(t.radius(999.))
                .bg(white())
                .shadow(vec![BoxShadow {
                    color: black().opacity(0.24),
                    offset: point(px(0.), px(1.)),
                    blur_radius: px(3.),
                    spread_radius: px(0.),
                    inset: false,
                }])
                .with_spring(
                    (id, 0usize),
                    SpringAnimation::new(SpringConfig::new(560., 34., 1.)).to(px(thumb_offset)),
                    |thumb, offset| thumb.ml(offset),
                ),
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
