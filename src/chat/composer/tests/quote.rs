use gpui_kit::base::Root;
use gpui_kit::{AppContext as _, Entity, Focusable as _, TestAppContext, VisualTestContext};

use crate::chat::composer::Composer;
use crate::settings::AppSettings;
use fluxer_model::AttachmentLimits;

fn composer(cx: &mut TestAppContext) -> (Entity<Composer>, &mut VisualTestContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        AppSettings::default().install(cx);
    });
    let mut composer = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| Composer::new("Message", AttachmentLimits::default(), window, cx));
        composer = Some(view.clone());
        Root::new(view, window, cx)
    });
    let composer = composer.unwrap();
    cx.update(|window, cx| {
        let composer = composer.clone();
        composer.update(cx, |composer, cx| composer.focus(window, cx));
        window.draw(cx).clear(cx);
    });
    (composer, cx)
}

fn draft(composer: &Entity<Composer>, cx: &mut VisualTestContext) -> String {
    cx.update(|_, cx| composer.read(cx).input.read(cx).value().to_string())
}

#[gpui_kit::test]
fn shift_enter_carries_a_quote_and_ends_it_on_an_empty_line(cx: &mut TestAppContext) {
    let (composer, cx) = composer(cx);
    cx.simulate_input("> hi");
    cx.simulate_keystrokes("shift-enter");
    assert_eq!(draft(&composer, cx), "> hi\n> ");
    cx.simulate_keystrokes("shift-enter");
    assert_eq!(draft(&composer, cx), "> hi\n");
    cx.simulate_input("plain");
    cx.simulate_keystrokes("shift-enter");
    assert_eq!(draft(&composer, cx), "> hi\nplain\n");
}

#[gpui_kit::test]
fn paste_without_focus_focuses_the_input_and_pastes(cx: &mut TestAppContext) {
    let (composer, cx) = composer(cx);
    cx.update(|window, cx| {
        window.blur(cx);
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("hello".into()));
        let composer = composer.clone();
        composer.update(cx, |composer, cx| composer.paste(window, cx));
    });
    cx.run_until_parked();
    assert_eq!(draft(&composer, cx), "hello");
    cx.update(|window, cx| {
        let focused = composer.read(cx).input.read(cx).focus_handle(cx);
        assert!(focused.is_focused(window));
    });
}
