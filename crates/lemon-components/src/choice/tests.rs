use gpui_kit::TestAppContext;

use super::{Blocked, RadioGroup, Segmented, Switch};
use crate::test_support::{Heard, click, press, show};

const FRUIT: [(u8, &str); 3] = [(1, "Lemon"), (2, "Lime"), (3, "Citron")];

#[gpui_kit::test]
fn a_switch_answers_the_mouse_and_the_keyboard(cx: &mut TestAppContext) {
    let heard = Heard::new();
    let on_toggle = heard.clone();
    let (_, cx) = show(
        move |_, _| {
            let on_toggle = on_toggle.clone();
            Switch::new("glass", "Frosted glass", false)
                .on_toggle(move |on, _, _| on_toggle.hear(on))
        },
        cx,
    );
    click("glass", cx);
    cx.simulate_keystrokes("tab");
    press("space", cx);
    assert_eq!(heard.take(), [true, true]);
}

#[gpui_kit::test]
fn a_blocked_segment_cannot_be_chosen(cx: &mut TestAppContext) {
    let heard = Heard::new();
    let on_select = heard.clone();
    let (_, cx) = show(
        move |_, _| {
            let on_select = on_select.clone();
            Segmented::new("fruit", FRUIT, 1)
                .blocked(|value| (value == 2).then_some("Out of season"))
                .on_select(move |value, _, _| on_select.hear(value))
        },
        cx,
    );
    click("fruit-1", cx);
    click("fruit-2", cx);
    assert_eq!(heard.take(), [3]);
}

#[gpui_kit::test]
fn the_keyboard_walks_past_a_blocked_radio(cx: &mut TestAppContext) {
    let heard = Heard::new();
    let on_select = heard.clone();
    let (_, cx) = show(
        move |_, _| {
            let on_select = on_select.clone();
            RadioGroup::new("fruit", FRUIT, 1)
                .blocked(|value| {
                    (value == 2).then_some(Blocked {
                        tag: "Soon",
                        reason: "Out of season",
                    })
                })
                .on_select(move |value, _, _| on_select.hear(value))
        },
        cx,
    );
    click("fruit-1", cx);
    cx.simulate_keystrokes("tab tab");
    press("enter", cx);
    assert_eq!(heard.take(), [3]);
}
