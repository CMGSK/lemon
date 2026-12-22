use std::time::Duration;

use anyhow::Result;
use fluxer_client::{GatewayEvent, MessageEvent};
use fluxer_model::{ChannelId, MessageId};
use gpui_kit::{AppContext as _, AsyncApp, Pixels, px};

use super::app::{Fixture, active_chat, run, select_channel, sent, wait_for_deliveries};

async fn open_chat(fixture: &Fixture, cx: &mut AsyncApp) -> Result<Vec<Pixels>> {
    for (id, text) in [("11", "one"), ("12", "two"), ("13", "three")] {
        let mut message = sent(id, "10", text, "");
        message["timestamp"] = format!("2026-01-01T{id}:00:00Z").into();
        fixture.history.push("10", message);
    }
    select_channel("10", "alpha", &fixture.main, cx);
    wait_for_deliveries(&fixture.main, &["sent", "sent", "sent"], cx).await;
    drawn_heights(fixture, cx)
}

fn drawn_heights(fixture: &Fixture, cx: &mut AsyncApp) -> Result<Vec<Pixels>> {
    cx.update_window(fixture.window, |_, window, cx| {
        window.simulate_next_frame(cx);
        window.draw(cx).clear(cx);
        active_chat(&fixture.main, cx)
            .read(cx)
            .rows_for_test()
            .iter()
            .map(|row| row.size.height)
            .collect()
    })
}

fn delete(id: u64, fixture: &Fixture, cx: &mut AsyncApp) {
    let event = GatewayEvent::Message(MessageEvent::Deleted {
        id: MessageId::new(id),
        channel_id: ChannelId::new(10),
    });
    cx.update(|cx| {
        let main = fixture.main.clone();
        main.update(cx, |main, cx| main.apply_live_for_test(event, cx));
    });
}

fn total(heights: &[Pixels]) -> Pixels {
    heights
        .iter()
        .copied()
        .fold(px(0.), |sum, height| sum + height)
}

#[test]
fn a_deleted_message_gives_up_its_room_gradually() {
    for id in [11, 12, 13] {
        run(async move |fixture, cx| {
            cx.update(|cx| cx.set_reduce_motion(false));
            let before = open_chat(fixture, cx).await?;
            assert_eq!(before.len(), 3);

            delete(id, fixture, cx);
            let first = drawn_heights(fixture, cx)?;
            assert_eq!(first.len(), 2);
            let given_up = total(&before) - total(&first);
            assert!(given_up < px(12.), "{id}: {before:?} {first:?}");

            cx.background_executor()
                .timer(Duration::from_millis(250))
                .await;
            let after = drawn_heights(fixture, cx)?;
            assert!(
                total(&after) < total(&first) - px(12.),
                "{first:?} {after:?}"
            );
            Ok(())
        });
    }
}

#[test]
fn without_animations_the_room_goes_at_once() {
    run(async |fixture, cx| {
        cx.update(|cx| cx.set_reduce_motion(true));
        let before = open_chat(fixture, cx).await?;
        delete(12, fixture, cx);
        let first = drawn_heights(fixture, cx)?;
        assert!(total(&first) < total(&before) - px(12.));
        assert_eq!(drawn_heights(fixture, cx)?, first);
        Ok(())
    });
}
