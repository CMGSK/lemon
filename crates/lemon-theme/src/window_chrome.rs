use gpui_kit::*;

#[derive(Default)]
struct Armed(bool);

impl Global for Armed {}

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
