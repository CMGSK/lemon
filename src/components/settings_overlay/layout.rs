//! Shared cards, rows, fields, and switches for the settings overlay, built
//! directly on Lemon's design tokens.

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    FocusTrapElement as _, Icon, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use gpui_kit::*;

use super::{CONTENT_MAX_WIDTH, FIELD_WIDTH, SIDEBAR_WIDTH};
use crate::components::modal_overlay::{self, OverlayCloseRequested};
use crate::components::smooth_scroll::SmoothScroll;
use crate::design::glide::Glide;
use crate::design::surface::{Tip as _, icon_button, sheet};
use crate::design::tokens::{GUTTER, Radius, Tokens};

/// A choice inside a [`field`], as tall as a segmented picker's.
const SEGMENT: Pixels = px(26.);

/// The recessed track of the segmented pickers, at the width every settings
/// control shares, holding dropdowns, inputs and their buttons so the page
/// reads as one family of controls.
pub(in crate::components) fn field(cx: &App) -> Div {
    let t = Tokens::get(cx);
    h_flex()
        .w(FIELD_WIDTH)
        .max_w_full()
        .p(px(3.))
        .gap(px(2.))
        .items_center()
        .rounded(t.radius_around(Radius::Control, 3.))
        .bg(t.well)
        .shadow(vec![t.edge()])
}

/// A dropdown for a [`field_slot`]. Attach the menu.
pub(in crate::components) fn dropdown(id: impl Into<ElementId>, label: SharedString) -> Button {
    Button::new(id)
        .w_full()
        .h(SEGMENT)
        .px(px(10.))
        .ghost()
        .small()
        .label(label)
        .dropdown_caret(true)
}

/// A square icon button sized to sit in a [`field`].
pub(in crate::components) fn field_button(
    id: impl Into<ElementId>,
    icon: IconName,
    cx: &App,
) -> Stateful<Div> {
    icon_button(id, icon, cx)
        .size(SEGMENT)
        .rounded(Tokens::get(cx).radius(Radius::Control))
}

/// The rest of a [`field`], for its dropdown or input.
pub(in crate::components) fn field_slot() -> Div {
    div().flex_1().min_w_0()
}

/// A grouped rounded card with an optional quiet label above it and hairline
/// dividers between its rows.
pub(in crate::components) fn section(
    title: Option<&'static str>,
    rows: Vec<AnyElement>,
    cx: &App,
) -> AnyElement {
    let t = Tokens::get(cx);
    let card_bg = if t.is_dark() {
        t.ink.opacity(0.035)
    } else {
        t.ink.opacity(0.03)
    };
    let hairline = t.hairline;
    let mut card = v_flex()
        .w_full()
        .rounded(t.radius(Radius::Card))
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
pub(in crate::components) fn row(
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
pub(in crate::components) fn reset_button(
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
            .rounded(t.radius(Radius::Control))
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
pub(in crate::components) fn matches_query(query: &str, terms: &[&str]) -> bool {
    if query.is_empty() {
        return true;
    }
    terms
        .iter()
        .any(|term| term.to_ascii_lowercase().contains(query))
}

/// The head of a full-window settings sidebar: closes the overlay.
pub(in crate::components) fn back_to_chats<V: EventEmitter<OverlayCloseRequested>>(
    cx: &Context<V>,
) -> Stateful<Div> {
    let t = Tokens::get(cx);
    let (hover, ink) = (t.hover, t.ink);
    h_flex()
        .id("settings-back")
        .h(px(34.))
        .px(px(10.))
        .gap(px(10.))
        .rounded(t.radius(Radius::Control))
        .text_size(px(13.5))
        .text_color(t.ink_muted)
        .cursor_pointer()
        .hover(move |s| s.bg(hover).text_color(ink))
        .on_click(modal_overlay::dismiss_listener(cx))
        .child(Icon::new(IconName::ArrowLeft).size(px(15.)).flex_none())
        .child(div().flex_1().child("Back to chats"))
        .child(
            div()
                .px(px(6.))
                .py(px(2.))
                .rounded(t.radius(Radius::Chip))
                .bg(t.hover)
                .text_size(px(10.5))
                .text_color(t.ink_faint)
                .child("Esc"),
        )
}

/// A quiet label over a group of sidebar entries.
pub(in crate::components) fn nav_heading(label: &'static str, cx: &App) -> Div {
    div()
        .px(px(10.))
        .pt(px(14.))
        .pb(px(4.))
        .text_size(px(11.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(Tokens::get(cx).ink_faint)
        .child(label)
}

/// A settings page that takes the window, as the app does: the sidebar rests
/// on the window frost and the content on a sheet, rising in with `entrance`.
pub(in crate::components) fn window_page<V: EventEmitter<OverlayCloseRequested>>(
    id: &'static str,
    frame: Stateful<Div>,
    focus: &FocusHandle,
    entrance: f32,
    sidebar: impl IntoElement,
    content: impl IntoElement,
    cx: &Context<V>,
) -> impl IntoElement {
    let backdrop = div().id((id, 0usize)).absolute().inset_0().occlude();
    let pane = h_flex()
        .id((id, 1usize))
        .size_full()
        .py(px(GUTTER))
        .pr(px(GUTTER))
        .mt(px((1. - entrance) * 10.))
        .opacity(entrance)
        .text_color(Tokens::get(cx).ink)
        .occlude()
        .child(sidebar)
        .child(
            sheet(cx)
                .flex()
                .flex_1()
                .h_full()
                .min_w_0()
                .ml(px(GUTTER))
                .child(content),
        )
        .focus_trap((id, 2usize), focus);
    modal_overlay::render(frame, backdrop, pane, cx)
}

/// The sidebar column of a [`window_page`].
pub(in crate::components) fn sidebar() -> Div {
    v_flex()
        .w(SIDEBAR_WIDTH)
        .h_full()
        .flex_none()
        .p(px(12.))
        .gap(px(10.))
}

/// A sidebar entry, lit by the `glide` capsule while its page is open.
pub(in crate::components) fn nav_item(
    id: impl Into<ElementId>,
    icon: IconName,
    title: &'static str,
    active: bool,
    glide: &Glide,
    cx: &App,
) -> Stateful<Div> {
    let t = Tokens::get(cx);
    let (hover, ink, faint) = (t.hover, t.ink, t.ink_faint);
    let row = h_flex()
        .id(id)
        .h(px(34.))
        .px(px(10.))
        .gap(px(10.))
        .rounded(t.radius(Radius::Control))
        .text_size(px(13.5))
        .text_color(ink)
        .cursor_pointer()
        .child(
            Icon::new(icon)
                .size(px(15.))
                .flex_none()
                .text_color(if active { ink } else { faint }),
        )
        .child(title);
    if active {
        row.relative()
            .font_weight(FontWeight::MEDIUM)
            .child(glide.mark())
    } else {
        row.hover(move |s| s.bg(hover))
    }
}

/// A page's title and what it is for.
pub(in crate::components) fn page_header(
    title: impl Into<SharedString>,
    subtitle: impl Into<SharedString>,
    cx: &App,
) -> Div {
    let t = Tokens::get(cx);
    v_flex()
        .gap(px(4.))
        .mb(px(8.))
        .child(
            div()
                .text_size(px(22.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.ink)
                .child(title.into()),
        )
        .child(
            div()
                .text_size(px(13.))
                .text_color(t.ink_muted)
                .child(subtitle.into()),
        )
}

/// The scrolling content column of a [`window_page`], fading in by `shown`
/// as it replaces the last page.
pub(in crate::components) fn page_body(
    id: &'static str,
    scroll: &ScrollHandle,
    shown: f32,
    children: impl IntoIterator<Item = AnyElement>,
) -> Div {
    div().flex_1().min_w_0().h_full().child(SmoothScroll::new(
        (id, 0usize),
        scroll,
        div()
            .id((id, 1usize))
            .size_full()
            .overflow_y_scroll()
            .track_scroll(scroll)
            .child(
                v_flex()
                    .w_full()
                    .max_w(CONTENT_MAX_WIDTH)
                    .mx_auto()
                    .px(px(36.))
                    .pt(px(32. + 6. * (1. - shown)))
                    .pb(px(40.))
                    .opacity(shown)
                    .gap(px(18.))
                    .children(children),
            ),
    ))
}
