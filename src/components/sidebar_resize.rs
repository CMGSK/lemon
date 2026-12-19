//! Dragging the channel list wider or narrower by a grip in the gutter on
//! its trailing edge. The width is saved, and double-clicking the grip puts
//! it back to the default.

use gpui_kit::*;

use crate::design::tokens::{GUTTER, Tokens};
use crate::settings::AppSettings;

pub(crate) const DEFAULT_WIDTH: u16 = 252;
pub(crate) const MIN_WIDTH: u16 = 240;
const MAX_WIDTH: u16 = 440;

/// What a drag of the grip carries, and the nothing it draws under the pointer.
pub(crate) struct SidebarDrag;

impl Render for SidebarDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

/// The saved width, kept within bounds.
pub(crate) fn width(cx: &App) -> Pixels {
    px(clamp(AppSettings::get(cx).sidebar_width) as f32)
}

/// Follows the pointer at `x` during a drag, for a list whose leading edge is
/// at `left`. Returns `true` when the saved width actually changed.
pub(crate) fn follow(x: Pixels, left: Pixels, cx: &mut App) -> bool {
    let width = clamp(f32::from(x - left).round().max(0.) as u16);
    if width != AppSettings::get(cx).sidebar_width {
        AppSettings::update(cx, |s| s.sidebar_width = width);
        true
    } else {
        false
    }
}

/// The grip: an invisible strip over the gutter that shows a line while
/// hovered or held. Place it in a `relative` parent the list fills.
pub(crate) fn grip(cx: &App) -> impl IntoElement {
    let t = Tokens::get(cx);
    let line = t.ink.opacity(0.22);
    div()
        .id("sidebar-grip")
        .group("sidebar-grip")
        .absolute()
        .top_0()
        .bottom_0()
        .right(px(-GUTTER))
        .w(px(GUTTER))
        .flex()
        .justify_center()
        .cursor(CursorStyle::ResizeLeftRight)
        .on_drag(SidebarDrag, |_, _, _, cx| cx.new(|_| SidebarDrag))
        .on_click(|event, window, cx| {
            if event.click_count() == 2 {
                AppSettings::update(cx, |s| s.sidebar_width = DEFAULT_WIDTH);
                window.refresh();
            }
        })
        .child(
            div()
                .w(px(2.))
                .my(px(24.))
                .rounded_full()
                .group_hover("sidebar-grip", move |s| s.bg(line)),
        )
}

fn clamp(width: u16) -> u16 {
    width.clamp(MIN_WIDTH, MAX_WIDTH)
}
