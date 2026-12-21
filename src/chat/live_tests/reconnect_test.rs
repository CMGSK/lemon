//! What the open chat does when the gateway comes back with a new session,
//! which never replays the messages sent in between.

use fluxer_client::GatewayEvent;

use super::app::{run, select_channel, sent, wait_for_deliveries};

#[test]
fn a_new_session_brings_in_what_the_open_chat_missed() {
    run(async |fixture, cx| {
        let main = &fixture.main;
        fixture.history.push("10", sent("11", "10", "before", ""));
        select_channel("10", "alpha", main, cx);
        wait_for_deliveries(main, &["sent"], cx).await;

        fixture.history.push("10", sent("12", "10", "missed", ""));
        cx.update(|cx| {
            main.update(cx, |main, cx| {
                main.apply_live_for_test(GatewayEvent::SessionStarted, cx);
            });
        });
        wait_for_deliveries(main, &["sent", "sent"], cx).await;
        Ok(())
    });
}
