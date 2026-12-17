//! The content sheet's header, which doubles as the window's title bar: what
//! the pane shows, then its tools in one glass group.

use gpui_kit::component::Icon;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::components::emoji_text::EmojiText;
use crate::design::tokens::{CONTROL_RADIUS, Tokens};
use crate::design::window_chrome::drag_region;

#[derive(IntoElement)]
pub struct PaneHeader {
    icon: Icon,
    title: SharedString,
    tools: Vec<AnyElement>,
}

impl PaneHeader {
    pub fn new(icon: impl Into<Icon>, title: SharedString) -> Self {
        Self {
            icon: icon.into(),
            title,
            tools: Vec::new(),
        }
    }

    pub fn tool(mut self, tool: impl IntoElement) -> Self {
        self.tools.push(tool.into_any_element());
        self
    }
}

impl RenderOnce for PaneHeader {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Tokens::get(cx);
        drag_region(div().id("pane-header"))
            .flex()
            .flex_none()
            .items_center()
            .h(px(64.))
            .pl(px(18.))
            .pr(px(14.))
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(34.))
                    .rounded(t.radius(11.))
                    .bg(t.well)
                    .shadow(vec![t.edge()])
                    .child(self.icon.size(px(17.)).text_color(t.ink_muted)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.ink)
                    .child(EmojiText::new(self.title)),
            )
            .when(!self.tools.is_empty(), |header| {
                header.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(2.))
                        .p(px(3.))
                        .rounded(t.radius(CONTROL_RADIUS + 3.))
                        .bg(t.well)
                        .shadow(vec![t.edge()])
                        .children(self.tools),
                )
            })
    }
}
