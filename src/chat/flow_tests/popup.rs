use std::time::Duration;

use fluxer_model::MessageId;
use gpui_kit::{AsyncApp, Entity};

use super::app::{Fixture, active_chat, run, select_channel, sent, wait_for_deliveries};
use crate::chat::DeleteRequested;
use crate::shell::main_view::MainView;

fn ask(fixture: &Fixture, cx: &mut AsyncApp) {
    cx.update(|cx| {
        let chat = active_chat(&fixture.main, cx).clone();
        chat.update(cx, |_, cx| {
            cx.emit(DeleteRequested {
                message: MessageId::new(11),
                error: None,
            });
        });
    });
}

fn drawn(main: &Entity<MainView>, cx: &mut AsyncApp) -> (bool, bool) {
    cx.update(|cx| main.read(cx).overlays_for_test())
}

#[test]
fn a_closing_dialog_gives_the_window_back_before_it_is_gone() {
    run(async |fixture, cx| {
        cx.update(|cx| cx.set_reduce_motion(false));
        fixture.history.push("10", sent("11", "10", "hello", ""));
        select_channel("10", "alpha", &fixture.main, cx);
        wait_for_deliveries(&fixture.main, &["sent"], cx).await;

        let main = fixture.main.clone();
        let before = fixture.window.update(cx, |_, window, cx| {
            let focus = main.read(cx).composer_focus_for_test(cx);
            focus.focus(window, cx);
            focus
        })?;
        ask(fixture, cx);
        assert_eq!(drawn(&main, cx), (true, false));
        fixture.window.update(cx, |_, window, cx| {
            assert!(!before.is_focused(window));
            main.update(cx, |main, cx| main.close_overlay_for_test(window, cx));
            assert!(before.is_focused(window));
        })?;
        assert_eq!(drawn(&main, cx), (false, true));

        ask(fixture, cx);
        assert_eq!(drawn(&main, cx), (true, true));
        for _ in 0..100 {
            if drawn(&main, cx) == (true, false) {
                return Ok(());
            }
            cx.background_executor()
                .timer(Duration::from_millis(20))
                .await;
        }
        panic!("the closed dialog never left");
    });
}
