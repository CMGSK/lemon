use std::time::Duration;

use fluxer_client::GatewayEvent;
use gpui_kit::test::TestWindowExt as _;
use serde_json::json;

use super::app::run;
use crate::stream::share_picker::ShareDoor;

#[test]
fn leaving_hangs_up_after_the_share_picker_was_open() {
    run(async |fixture, cx| {
        cx.update(|cx| cx.set_reduce_motion(true));
        let main = fixture.main.clone();
        fixture
            .guilds
            .set(vec![json!({"id": "1", "name": "Grove"})]);
        let described = serde_json::from_value(json!({"id": "1"}))?;
        cx.update(|cx| {
            main.update(cx, |main, cx| {
                main.apply_live_for_test(GatewayEvent::GuildVoiceStates(described), cx);
            });
        });
        while cx.update(|cx| main.read(cx).open_guild_for_test().is_none()) {
            cx.background_executor()
                .timer(Duration::from_millis(20))
                .await;
        }

        let call = fixture.window.update(cx, |_, window, cx| {
            main.update(cx, |main, cx| main.join_for_test("20", window, cx))
        })?;
        cx.update(|cx| ShareDoor::show_picker(&call, cx));
        // No await while the picker is open, or it would capture the windows on this desktop.
        fixture.window.update(cx, |_, window, cx| {
            assert_eq!(main.read(cx).overlays_for_test(), (true, false));
            main.update(cx, |main, cx| main.close_overlay_for_test(window, cx));
            call.update(cx, |call, cx| call.leave(cx));
        })?;

        let ended = call.downgrade();
        drop(call);
        for _ in 0..100 {
            fixture.window.update(cx, |_, window, cx| {
                window.render_frame(cx);
            })?;
            if ended.upgrade().is_none() {
                return Ok(());
            }
            cx.background_executor()
                .timer(Duration::from_millis(20))
                .await;
        }
        panic!("something still holds the call after leaving it");
    });
}
