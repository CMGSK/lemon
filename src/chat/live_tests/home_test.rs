use fluxer_client::GatewayEvent;
use fluxer_model::{Channel, ChannelId, GuildId};
use gpui_kit::{AsyncApp, Entity};
use serde_json::json;

use super::app::run;
use crate::channel_list::ChannelSelected;
use crate::shell::main_view::MainView;

fn dm(id: &str, with: &str) -> Channel {
    let recipient = json!({"id": id, "username": with});
    serde_json::from_value(json!({"id": id, "type": 1, "recipients": [recipient]})).unwrap()
}

fn apply(event: GatewayEvent, main: &Entity<MainView>, cx: &mut AsyncApp) {
    cx.update(|cx| main.update(cx, |main, cx| main.apply_live_for_test(event, cx)));
}

fn open(channel: &Channel, main: &Entity<MainView>, cx: &mut AsyncApp) {
    let channel = ChannelSelected::from(channel);
    cx.update(|cx| main.update(cx, |main, cx| main.select_channel_for_test(channel, cx)));
}

fn visit_a_server_and_come_back(main: &Entity<MainView>, cx: &mut AsyncApp) -> Option<String> {
    let servers = cx.update(|cx| main.read(cx).servers_for_test().clone());
    cx.update(|cx| servers.update(cx, |rail, cx| rail.select_for_test(GuildId::new(1), cx)));
    cx.update(|cx| assert!(main.read(cx).open_guild_for_test().is_some()));
    cx.update(|cx| servers.update(cx, |rail, cx| rail.select_home_for_test(cx)));
    cx.update(|cx| {
        let main = main.read(cx);
        assert_eq!(main.open_guild_for_test(), None);
        main.active_chat_for_test()
            .map(|chat| chat.read(cx).name().to_string())
    })
}

#[test]
fn coming_back_to_direct_messages_opens_what_was_open_last() {
    run(async |fixture, cx| {
        let main = &fixture.main;
        let (aria, bo) = (dm("10", "aria"), dm("20", "bo"));
        for channel in [&aria, &bo] {
            apply(
                GatewayEvent::PrivateChannelChanged(channel.clone()),
                main,
                cx,
            );
        }
        assert_eq!(visit_a_server_and_come_back(main, cx), None);

        open(&bo, main, cx);
        open(&aria, main, cx);
        assert_eq!(
            visit_a_server_and_come_back(main, cx).as_deref(),
            Some("aria")
        );

        cx.update(|cx| main.update(cx, |main, cx| main.select_friends_for_test(cx)));
        assert_eq!(visit_a_server_and_come_back(main, cx), None);
        Ok(())
    });
}

#[test]
fn a_direct_message_closed_meanwhile_leaves_friends_open() {
    run(async |fixture, cx| {
        let main = &fixture.main;
        let aria = dm("10", "aria");
        apply(GatewayEvent::PrivateChannelChanged(aria.clone()), main, cx);
        open(&aria, main, cx);
        let servers = cx.update(|cx| main.read(cx).servers_for_test().clone());
        cx.update(|cx| servers.update(cx, |rail, cx| rail.select_for_test(GuildId::new(1), cx)));

        apply(
            GatewayEvent::PrivateChannelRemoved(ChannelId::new(10)),
            main,
            cx,
        );
        assert_eq!(visit_a_server_and_come_back(main, cx), None);
        Ok(())
    });
}
