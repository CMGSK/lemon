use gpui_kit::TestAppContext;

use super::Dialog;
use crate::button::Button;
use crate::test_support::{Heard, press, show};

fn ask(cx: &mut TestAppContext) -> (Heard<&'static str>, &mut gpui_kit::VisualTestContext) {
    let heard = Heard::new();
    let hear = heard.clone();
    let focus = cx.update(|cx| cx.focus_handle());
    let shown_focus = focus.clone();
    let (_, cx) = show(
        move |_, _| {
            let focus = shown_focus.clone();
            let (cancel, delete) = (hear.clone(), hear.clone());
            let (dismiss, confirm) = (hear.clone(), hear.clone());
            Dialog::new("ask", "Delete it?", &focus, 1., move |_, _| {
                dismiss.hear("dismiss")
            })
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
    (heard, cx)
}

#[gpui_kit::test]
fn enter_confirms_only_while_no_button_has_the_focus(cx: &mut TestAppContext) {
    let (heard, cx) = ask(cx);
    press("enter", cx);
    assert_eq!(heard.take(), ["confirm"]);
    cx.simulate_keystrokes("tab tab");
    press("enter", cx);
    assert_eq!(heard.take(), ["cancel"]);
}

#[gpui_kit::test]
fn escape_dismisses_and_tab_stays_inside(cx: &mut TestAppContext) {
    let (heard, cx) = ask(cx);
    cx.simulate_keystrokes("tab tab tab tab");
    press("enter", cx);
    press("escape", cx);
    assert_eq!(heard.take(), ["dismiss", "dismiss"]);
}
