use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::example::held;
use lemon_components::control::{focusable, pressable};
use lemon_theme::tokens::{Radius, TextSize, Tokens};

pub(super) struct Group {
    pub title: &'static str,
    pub terms: &'static [&'static str],
    pub examples: fn(&mut Window, &mut App) -> Vec<AnyElement>,
}

pub(super) fn group(
    group: &Group,
    searching: bool,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let title = group.title;
    let (open, set_open) = held(
        SharedString::from(format!("design-open-{title}")),
        true,
        window,
        cx,
    );
    let open = open || searching;
    let examples = open.then(|| (group.examples)(window, cx));
    let t = Tokens::get(cx);
    let hover = t.hover;
    let header = h_flex()
        .id(title)
        .debug_selector(move || format!("design-{title}"))
        .role(Role::Button)
        .aria_label(title)
        .aria_expanded(open)
        .w_full()
        .h(px(44.))
        .px(px(10.))
        .items_center()
        .justify_between()
        .rounded(t.radius(Radius::Control))
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .text_size(TextSize::Title)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.ink)
        .child(title)
        .child(
            Icon::new(match open {
                true => IconName::ChevronDown,
                false => IconName::ChevronRight,
            })
            .size(px(16.))
            .text_color(t.ink_muted),
        );
    let header = focusable(header, Vec::new(), t.accent_text);
    v_flex()
        .w_full()
        .py(px(6.))
        .border_b_1()
        .border_color(t.hairline)
        .child(pressable(
            header,
            Some(Box::new(move |_, _, cx| set_open(!open, cx))),
        ))
        .when_some(examples, |group, examples| {
            group.child(
                v_flex()
                    .w_full()
                    .px(px(10.))
                    .pt(px(6.))
                    .pb(px(18.))
                    .gap(px(20.))
                    .children(examples),
            )
        })
        .into_any_element()
}
