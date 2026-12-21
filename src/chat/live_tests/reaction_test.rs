//! Quick clicks on a reaction, against a server that holds each request.

use std::time::Duration;

use anyhow::{Context as _, Result};
use fluxer_client::{GatewayEvent, MessageEvent};
use fluxer_model::{ChannelId, MessageId, ReactionChange, ReactionEmoji, ReactionEvent, UserId};
use gpui_kit::{AsyncApp, Entity};

use super::app::{Fixture, active_chat, run, select_channel, sent, wait_for_deliveries};
use crate::shell::main_view::MainView;

const MESSAGE: MessageId = MessageId::new(11);

fn lemon() -> ReactionEmoji {
    ReactionEmoji::unicode("🍋")
}

async fn open_chat(fixture: &Fixture, cx: &mut AsyncApp) {
    fixture.history.push("10", sent("11", "10", "hello", ""));
    select_channel("10", "alpha", &fixture.main, cx);
    wait_for_deliveries(&fixture.main, &["sent"], cx).await;
}

fn click(fixture: &Fixture, cx: &mut AsyncApp) -> Result<()> {
    fixture.window.update(cx, |_, window, cx| {
        let chat = active_chat(&fixture.main, cx).clone();
        chat.update(cx, |chat, cx| {
            chat.toggle_reaction(&MESSAGE, lemon(), window, cx)
        });
    })
}

fn shown(main: &Entity<MainView>, cx: &mut AsyncApp) -> bool {
    cx.update(|cx| {
        active_chat(main, cx)
            .read(cx)
            .reacted_for_test(&MESSAGE, &lemon())
    })
}

async fn wait_until_shown(on: bool, main: &Entity<MainView>, cx: &mut AsyncApp) {
    for _ in 0..100 {
        if shown(main, cx) == on {
            return;
        }
        cx.background_executor()
            .timer(Duration::from_millis(20))
            .await;
    }
    panic!("the reaction never showed as {on}");
}

#[test]
fn quick_clicks_reach_the_server_in_order_and_end_on_the_last() {
    run(async |fixture, cx| {
        open_chat(fixture, cx).await;
        click(fixture, cx)?;
        let first = fixture.reactions.recv().await.context("no request")?;
        assert_eq!(first.method, "PUT");

        click(fixture, cx)?;
        click(fixture, cx)?;
        click(fixture, cx)?;
        assert!(!shown(&fixture.main, cx));

        // The gateway reports the first click after the later ones.
        let echo = GatewayEvent::Message(MessageEvent::Reacted(ReactionEvent {
            channel_id: ChannelId::new(10),
            message_id: MESSAGE,
            changes: vec![ReactionChange::Added {
                user: UserId::new(1),
                emoji: lemon(),
            }],
        }));
        cx.update(|cx| {
            let main = fixture.main.clone();
            main.update(cx, |main, cx| main.apply_live_for_test(echo, cx));
        });
        assert!(!shown(&fixture.main, cx));

        cx.background_executor()
            .timer(Duration::from_millis(50))
            .await;
        assert!(
            fixture.reactions.try_recv().is_err(),
            "a second request overlapped the first"
        );
        first.respond(204)?;
        let second = fixture.reactions.recv().await.context("no request")?;
        assert_eq!(second.method, "DELETE");
        second.respond(204)?;

        cx.background_executor()
            .timer(Duration::from_millis(50))
            .await;
        assert!(fixture.reactions.try_recv().is_err());
        assert!(!shown(&fixture.main, cx));
        Ok(())
    });
}

#[test]
fn a_refused_click_shows_what_the_server_has() {
    run(async |fixture, cx| {
        open_chat(fixture, cx).await;
        click(fixture, cx)?;
        assert!(shown(&fixture.main, cx));
        let on = fixture.reactions.recv().await.context("no request")?;
        on.respond(204)?;

        // Refused after an earlier click went through: it stays on.
        cx.background_executor()
            .timer(Duration::from_millis(50))
            .await;
        click(fixture, cx)?;
        assert!(!shown(&fixture.main, cx));
        let off = fixture.reactions.recv().await.context("no request")?;
        assert_eq!(off.method, "DELETE");
        off.respond(500)?;
        wait_until_shown(true, &fixture.main, cx).await;
        Ok(())
    });
}
