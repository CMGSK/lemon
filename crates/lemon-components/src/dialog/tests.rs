use gpui_kit::{Modifiers, TestAppContext, point, px};

use super::Dialog;
use crate::button::Button;
use crate::test_support::{Heard, Shown, click, press, show};

fn ask(
    closing: bool,
    cx: &mut TestAppContext,
) -> (Heard<&'static str>, Shown, &mut gpui_kit::VisualTestContext) {
    let heard = Heard::new();
    let hear = heard.clone();
    let focus = cx.update(|cx| cx.focus_handle());
    let shown_focus = focus.clone();
    let (shown, cx) = show(
        move |_, _| {
            let focus = shown_focus.clone();
            let (cancel, delete) = (hear.clone(), hear.clone());
            let (dismiss, confirm) = (hear.clone(), hear.clone());
            Dialog::new("ask", "Delete it?", &focus, 1., move |_, _| {
                dismiss.hear("dismiss");
            })
            .closing(closing)
            .on_confirm(move |_, _| confirm.hear("confirm"))
            .action(Button::new("no", "Cancel").on_click(move |_, _, _| cancel.hear("cancel")))
            .action(Button::new("yes", "Delete").on_click(move |_, _, _| delete.hear("delete")))
        },
        cx,
    );
    cx.update(|window, cx| {
        window.focus(&focus, cx);
        window.draw(cx).clear(cx);
    });
    (heard, shown, cx)
}

#[gpui_kit::test]
fn enter_confirms_only_while_no_button_has_the_focus(cx: &mut TestAppContext) {
    let (heard, _, cx) = ask(false, cx);
    press("enter", cx);
    assert_eq!(heard.take(), ["confirm"]);
    cx.simulate_keystrokes("tab tab");
    press("enter", cx);
    assert_eq!(heard.take(), ["cancel"]);
}

#[gpui_kit::test]
fn escape_dismisses_and_tab_stays_inside(cx: &mut TestAppContext) {
    let (heard, _, cx) = ask(false, cx);
    cx.simulate_keystrokes("tab tab tab tab");
    press("enter", cx);
    press("escape", cx);
    assert_eq!(heard.take(), ["dismiss", "dismiss"]);
}

#[gpui_kit::test]
fn a_closing_dialog_ignores_clicks_and_lets_the_rest_through(cx: &mut TestAppContext) {
    let (heard, shown, cx) = ask(true, cx);
    click("yes", cx);
    click("no", cx);
    assert!(heard.take().is_empty());
    assert_eq!(shown.row_clicks.get(), 0);
    let window = cx.update(|window, _| window.viewport_size());
    cx.simulate_click(point(px(5.), window.height - px(5.)), Modifiers::default());
    assert!(heard.take().is_empty());
    assert_eq!(shown.row_clicks.get(), 1);
}
