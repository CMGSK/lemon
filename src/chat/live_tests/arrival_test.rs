use std::time::Duration;

use anyhow::Result;
use fluxer_client::{GatewayEvent, MessageEvent};
use gpui_kit::{AppContext as _, AsyncApp, Bounds, Pixels, px};

use super::app::{Fixture, active_chat, next_post, run, select_channel, sent, wait_for_deliveries};

const FOOT: Pixels = px(16.);

async fn open_full_chat(fixture: &Fixture, cx: &mut AsyncApp) -> Result<Vec<Bounds<Pixels>>> {
    for id in 100..140 {
        fixture
            .history
            .push("10", sent(&id.to_string(), "10", "hello", ""));
    }
    select_channel("10", "alpha", &fixture.main, cx);
    wait_for_deliveries(&fixture.main, &["sent"; 40], cx).await;
    for _ in 0..3 {
        draw(fixture, cx)?;
    }
    draw(fixture, cx)
}

fn draw(fixture: &Fixture, cx: &mut AsyncApp) -> Result<Vec<Bounds<Pixels>>> {
    cx.update_window(fixture.window, |_, window, cx| {
        window.simulate_next_frame(cx);
        window.draw(cx).clear(cx);
        active_chat(&fixture.main, cx).read(cx).rows_for_test()
    })
}

fn send(fixture: &Fixture, cx: &mut AsyncApp) -> Result<()> {
    let main = fixture.main.clone();
    fixture.window.update(cx, |_, window, cx| {
        let chat = active_chat(&main, cx).clone();
        chat.update(cx, |chat, cx| {
            chat.submit_for_test("a new one", None, window, cx)
        })
    })?
}

async fn wait(millis: u64, cx: &mut AsyncApp) {
    cx.background_executor()
        .timer(Duration::from_millis(millis))
        .await;
}

fn last(rows: &[Bounds<Pixels>]) -> Bounds<Pixels> {
    *rows.last().unwrap()
}

#[test]
fn a_sent_message_slides_the_chat_up_and_the_echo_does_not_cut_it_short() {
    run(async |fixture, cx| {
        cx.update(|cx| cx.set_reduce_motion(false));
        let floor = last(&open_full_chat(fixture, cx).await?).bottom();

        send(fixture, cx)?;
        let first = last(&draw(fixture, cx)?);
        assert_eq!(first.bottom(), floor);
        assert!(first.size.height < FOOT + px(4.), "{first:?}");

        let post = next_post(&mut fixture.posts, "10").await?;
        let echo = sent("200", "10", "a new one", &post.nonce("a new one")?);
        let echo = serde_json::from_value(echo)?;
        let main = fixture.main.clone();
        cx.update(|cx| {
            let event = GatewayEvent::Message(MessageEvent::Created(echo));
            main.update(cx, |main, cx| main.apply_live_for_test(event, cx));
        });
        wait(60, cx).await;
        draw(fixture, cx)?;
        let during = last(&draw(fixture, cx)?);
        assert_eq!(during.bottom(), floor);
        wait(400, cx).await;
        draw(fixture, cx)?;
        let after = last(&draw(fixture, cx)?);
        assert_eq!(after.bottom(), floor);
        assert!(
            after.size.height > during.size.height + px(4.),
            "{during:?} {after:?}"
        );
        assert!(after.size.height > FOOT + px(20.));
        Ok(())
    });
}

#[test]
fn without_animations_a_sent_message_is_there_at_once() {
    run(async |fixture, cx| {
        cx.update(|cx| cx.set_reduce_motion(true));
        open_full_chat(fixture, cx).await?;
        send(fixture, cx)?;
        let first = last(&draw(fixture, cx)?);
        wait(100, cx).await;
        assert_eq!(last(&draw(fixture, cx)?), first);
        assert!(first.size.height > FOOT + px(20.));
        Ok(())
    });
}
