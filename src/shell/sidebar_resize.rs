use gpui_kit::*;

use crate::settings::AppSettings;
use lemon_theme::tokens::{GUTTER, SIDEBAR_MAX_WIDTH, SIDEBAR_MIN_WIDTH, SIDEBAR_WIDTH, Tokens};

pub(crate) struct SidebarDrag;

impl Render for SidebarDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

pub(crate) fn width(cx: &App) -> Pixels {
    px(f32::from(clamp(AppSettings::get(cx).sidebar_width)))
}

pub(crate) fn follow(x: Pixels, left: Pixels, cx: &mut App) -> bool {
    let width = clamp(f32::from(x - left).round().max(0.) as u16);
    if width != AppSettings::get(cx).sidebar_width {
        AppSettings::update(cx, |s| s.sidebar_width = width);
        true
    } else {
        false
    }
}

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
                AppSettings::update(cx, |s| s.sidebar_width = SIDEBAR_WIDTH);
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
    width.clamp(SIDEBAR_MIN_WIDTH, SIDEBAR_MAX_WIDTH)
}
