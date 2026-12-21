//! The window's own chrome, drawn by the app since there is no title bar:
//! regions that drag the window and maximize it on double click.

use gpui_kit::*;

/// Set on a press in a drag region; the first motion while set moves the
/// window. Waiting for motion keeps double click free to maximize.
#[derive(Default)]
struct Armed(bool);

impl Global for Armed {}

/// Makes an element move the window when dragged and maximize it on double
/// click. Controls inside it opt out with `press_guard`.
pub fn drag_region(el: Stateful<Div>) -> Stateful<Div> {
    el.on_mouse_down(MouseButton::Left, |event, window, cx| {
        let arm = !window.default_prevented() && event.click_count == 1;
        if event.click_count == 2 && !window.default_prevented() {
            window.zoom_window();
        }
        cx.set_global(Armed(arm));
    })
    .on_mouse_up(MouseButton::Left, |_, _, cx| cx.set_global(Armed(false)))
    .on_mouse_move(|event, window, cx| {
        let armed = cx.try_global::<Armed>().is_some_and(|a| a.0);
        if armed && event.pressed_button == Some(MouseButton::Left) {
            cx.set_global(Armed(false));
            window.start_window_move();
        }
    })
}
