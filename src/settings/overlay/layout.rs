use gpui_kit::assets::IconName;
use gpui_kit::component::{FocusTrapElement as _, h_flex, v_flex};
use gpui_kit::*;

use super::{CONTENT_MAX_WIDTH, FIELD_WIDTH, SIDEBAR_WIDTH};
use lemon_components::badge::Badge;
use lemon_components::card::section_label;
use lemon_components::nav::NavItem;
use lemon_components::overlay::{self, OverlayCloseRequested};
use lemon_components::smooth_scroll::SmoothScroll;
use lemon_theme::surface::sheet;
use lemon_theme::tokens::{GUTTER, TextSize, Tokens};

pub(crate) fn field_slot(control: impl IntoElement) -> Div {
    div().w(FIELD_WIDTH).max_w_full().child(control)
}

pub(crate) fn matches_query(query: &str, terms: &[&str]) -> bool {
    if query.is_empty() {
        return true;
    }
    terms
        .iter()
        .any(|term| term.to_ascii_lowercase().contains(query))
}

pub(crate) fn back_to_chats<V: EventEmitter<OverlayCloseRequested>>(cx: &Context<V>) -> NavItem {
    NavItem::new("settings-back", IconName::ArrowLeft, "Back to chats")
        .quiet()
        .trailing(Badge::key("Esc"))
        .on_click(overlay::dismiss_listener(cx))
}

pub(crate) fn nav_heading(label: &'static str, cx: &App) -> Div {
    section_label(label, cx).px(px(10.)).pt(px(14.)).pb(px(4.))
}

pub(crate) fn window_page<V: EventEmitter<OverlayCloseRequested>>(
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
    overlay::render(frame, backdrop, pane, cx)
}

pub(crate) fn sidebar() -> Div {
    v_flex()
        .w(SIDEBAR_WIDTH)
        .h_full()
        .flex_none()
        .p(px(12.))
        .gap(px(10.))
}

pub(crate) fn page_header(
    title: impl Into<SharedString>,
    subtitle: Option<SharedString>,
    cx: &App,
) -> Div {
    let t = Tokens::get(cx);
    v_flex()
        .gap(px(4.))
        .mb(px(8.))
        .child(
            div()
                .text_size(TextSize::Display)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.ink)
                .child(title.into()),
        )
        .children(subtitle.map(|subtitle| {
            div()
                .text_size(TextSize::Body)
                .text_color(t.ink_muted)
                .child(subtitle)
        }))
}

pub(crate) fn page_body(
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
