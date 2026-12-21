//! The content sheet's header, which doubles as the window's title bar: what
//! the pane shows, then a row of bare tool buttons on the trailing edge.

use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::text::EmojiText;
use lemon_theme::surface::press_guard;
use lemon_theme::tokens::{HEADER_HEIGHT, Radius, Tokens};
use lemon_theme::window_chrome::drag_region;

mod aurora;

pub use aurora::Aurora;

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

/// A header tool: a bare icon that lights up to ink while `on`.
pub fn tool_button(id: impl Into<ElementId>, icon: IconName, on: bool, cx: &App) -> Stateful<Div> {
    let t = Tokens::get(cx);
    let (hover, ink) = (t.hover, t.ink);
    press_guard(
        div()
            .id(id)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(34.))
            .rounded(t.radius(Radius::Control))
            .text_color(t.ink_muted)
            .cursor_pointer()
            .active(|s| s.opacity(0.75))
            .child(Icon::new(icon).size(px(18.))),
    )
    .when(on, |button| button.text_color(ink))
    .hover(move |s| s.bg(hover).text_color(ink))
}

impl RenderOnce for PaneHeader {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Tokens::get(cx);
        drag_region(div().id("pane-header"))
            .flex()
            .flex_none()
            .items_center()
            .h(px(HEADER_HEIGHT))
            .border_b_1()
            .border_color(t.hairline)
            .pl(px(16.))
            .pr(px(10.))
            .gap(px(10.))
            .child(self.icon.flex_none().size(px(20.)).text_color(t.ink_muted))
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
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(4.))
                    .children(self.tools),
            )
    }
}
