use gpui_kit::component::input::InputState;
use gpui_kit::{
    AppContext as _, Focusable as _, InteractiveElement as _, Modifiers, ParentElement as _,
    Styled as _, TestAppContext, div, point, px,
};

use super::TextField;
use crate::test_support::show;

#[gpui_kit::test]
fn a_press_on_the_icon_focuses_the_field_without_moving_it(cx: &mut TestAppContext) {
    let (_, cx) = show(
        |window, cx| {
            let state = window.use_keyed_state("state", cx, |window, cx| {
                cx.new(|cx| InputState::new(window, cx))
            });
            let state = state.read(cx).clone();
            let focused = state.read(cx).focus_handle(cx).is_focused(window);
            div()
                .w(px(240.))
                .child(
                    div()
                        .debug_selector(|| "field".to_owned())
                        .child(TextField::search(&state)),
                )
                .child(
                    div()
                        .debug_selector(move || format!("focused-{focused}"))
                        .h(px(1.)),
                )
        },
        cx,
    );
    let resting = cx.debug_bounds("field").unwrap();
    assert!(cx.debug_bounds("focused-false").is_some());
    cx.simulate_click(
        resting.origin + point(px(14.), px(16.)),
        Modifiers::default(),
    );
    assert!(cx.debug_bounds("focused-true").is_some());
    assert_eq!(cx.debug_bounds("field").unwrap(), resting);
}
