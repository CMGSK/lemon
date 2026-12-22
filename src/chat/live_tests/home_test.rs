use fluxer_client::GatewayEvent;
use fluxer_model::{Channel, ChannelId, GuildId, UserId};
use gpui_kit::{AsyncApp, Entity};
use serde_json::{Value, json};

use super::app::run;
use crate::channel_list::ChannelSelected;
use crate::settings::{AppSettings, LastDm};
use crate::shell::main_view::MainView;

fn described(id: &str, with: &str) -> Value {
    json!({"id": id, "type": 1, "recipients": [{"id": id, "username": with}]})
}

fn dm(id: &str, with: &str) -> Channel {
    serde_json::from_value(described(id, with)).unwrap()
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
    let shown = go_home(main, cx);
    cx.update(|cx| assert_eq!(main.read(cx).open_guild_for_test(), None));
    shown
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

fn ready() -> GatewayEvent {
    let channels = [described("10", "aria"), described("20", "bo")];
    GatewayEvent::SocialReady(
        serde_json::from_value(json!({"private_channels": channels})).unwrap(),
    )
}

fn go_home(main: &Entity<MainView>, cx: &mut AsyncApp) -> Option<String> {
    let servers = cx.update(|cx| main.read(cx).servers_for_test().clone());
    cx.update(|cx| servers.update(cx, |rail, cx| rail.select_home_for_test(cx)));
    shown(main, cx)
}

fn shown(main: &Entity<MainView>, cx: &mut AsyncApp) -> Option<String> {
    cx.update(|cx| {
        let chat = main.read(cx).active_chat_for_test()?;
        Some(chat.read(cx).name().to_string())
    })
}

#[test]
fn the_last_direct_message_opens_after_a_restart() {
    run(async |fixture, cx| {
        let bo = dm("20", "bo");
        apply(ready(), &fixture.main, cx);
        open(&bo, &fixture.main, cx);

        fixture.restart(cx).await?;
        apply(ready(), &fixture.main, cx);
        assert_eq!(go_home(&fixture.main, cx).as_deref(), Some("bo"));

        cx.update(|cx| {
            fixture
                .main
                .update(cx, |main, cx| main.select_friends_for_test(cx));
        });
        fixture.restart(cx).await?;
        apply(ready(), &fixture.main, cx);
        assert_eq!(go_home(&fixture.main, cx), None);
        Ok(())
    });
}

#[test]
fn a_visit_before_the_direct_messages_arrive_still_ends_on_the_last_one() {
    run(async |fixture, cx| {
        let aria = dm("10", "aria");
        apply(ready(), &fixture.main, cx);
        open(&aria, &fixture.main, cx);

        fixture.restart(cx).await?;
        assert_eq!(go_home(&fixture.main, cx), None);
        apply(ready(), &fixture.main, cx);
        assert_eq!(shown(&fixture.main, cx).as_deref(), Some("aria"));

        fixture.restart(cx).await?;
        assert_eq!(go_home(&fixture.main, cx), None);
        cx.update(|cx| {
            fixture
                .main
                .update(cx, |main, cx| main.select_friends_for_test(cx));
        });
        apply(ready(), &fixture.main, cx);
        assert_eq!(shown(&fixture.main, cx), None);
        Ok(())
    });
}

#[test]
fn another_accounts_last_direct_message_stays_out() {
    run(async |fixture, cx| {
        let aria = dm("10", "aria");
        cx.update(|cx| {
            let instance = fixture.instance().to_owned();
            AppSettings::update(cx, |settings| {
                settings.last_dm = Some(LastDm {
                    instance,
                    user_id: UserId::new(2),
                    channel_id: aria.id,
                });
            });
        });
        apply(ready(), &fixture.main, cx);
        assert_eq!(go_home(&fixture.main, cx), None);
        Ok(())
    });
}
