use gpui_kit::TestAppContext;
use gpui_kit::assets::IconName;

use super::{Button, IconButton};
use crate::test_support::{Heard, click, press, show};

fn save(clicks: &Heard<()>) -> Button {
    let clicks = clicks.clone();
    Button::new("save", "Save changes").on_click(move |_, _, _| clicks.hear(()))
}

fn close(clicks: &Heard<()>) -> IconButton {
    let clicks = clicks.clone();
    IconButton::new("close", IconName::Close, "Close").on_click(move |_, _, _| clicks.hear(()))
}

#[gpui_kit::test]
fn a_click_fires_once_and_leaves_the_text_field_focused(cx: &mut TestAppContext) {
    let clicks = Heard::new();
    let heard = clicks.clone();
    let (shown, cx) = show(move |_, _| save(&heard), cx);
    click("save", cx);
    assert_eq!(clicks.take().len(), 1);
    assert!(shown.input_focused(cx));
}

#[gpui_kit::test]
fn a_click_does_not_reach_the_row_that_holds_the_button(cx: &mut TestAppContext) {
    let clicks = Heard::new();
    let heard = clicks.clone();
    let (shown, cx) = show(move |_, _| close(&heard), cx);
    click("close", cx);
    assert_eq!((clicks.take().len(), shown.row_clicks.get()), (1, 0));
}

#[gpui_kit::test]
fn tab_reaches_a_button_and_the_keyboard_presses_it(cx: &mut TestAppContext) {
    let clicks = Heard::new();
    let heard = clicks.clone();
    let (shown, cx) = show(move |_, _| save(&heard), cx);
    cx.simulate_keystrokes("tab");
    assert!(!shown.input_focused(cx));
    press("enter", cx);
    press("space", cx);
    assert_eq!((clicks.take().len(), shown.row_clicks.get()), (2, 0));
}

#[gpui_kit::test]
fn tab_reaches_an_icon_button_shown_only_on_hover(cx: &mut TestAppContext) {
    let clicks = Heard::new();
    let heard = clicks.clone();
    let (_, cx) = show(move |_, _| close(&heard).reveal_with("row"), cx);
    cx.simulate_keystrokes("tab");
    press("enter", cx);
    assert_eq!(clicks.take().len(), 1);
}

#[gpui_kit::test]
fn a_disabled_button_does_nothing(cx: &mut TestAppContext) {
    let clicks = Heard::new();
    let heard = clicks.clone();
    let (_, cx) = show(move |_, _| save(&heard).disabled(true), cx);
    click("save", cx);
    cx.simulate_keystrokes("tab");
    press("enter", cx);
    assert!(clicks.take().is_empty());
}

#[gpui_kit::test]
fn a_disabled_icon_button_does_nothing(cx: &mut TestAppContext) {
    let clicks = Heard::new();
    let heard = clicks.clone();
    let (_, cx) = show(move |_, _| close(&heard).disabled(true), cx);
    click("close", cx);
    assert!(clicks.take().is_empty());
}

#[gpui_kit::test]
fn a_busy_button_keeps_its_size_and_ignores_presses(cx: &mut TestAppContext) {
    let clicks = Heard::new();
    let heard = clicks.clone();
    let (_, cx) = show(
        move |window, cx| {
            let busy = window.use_keyed_state("busy", cx, |_, _| false);
            let on = *busy.read(cx);
            let heard = heard.clone();
            Button::new("save", "Save changes")
                .icon(IconName::Plus)
                .busy(on)
                .on_click(move |_, _, cx| {
                    heard.hear(());
                    busy.update(cx, |busy, cx| {
                        *busy = true;
                        cx.notify();
                    });
                })
        },
        cx,
    );
    let resting = cx.debug_bounds("save").unwrap();
    click("save", cx);
    assert_eq!(cx.debug_bounds("save").unwrap(), resting);
    click("save", cx);
    assert_eq!(clicks.take().len(), 1);
}
