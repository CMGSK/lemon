//! What the open chat does when its server renames or deletes the channel.

use fluxer_client::GatewayEvent;
use fluxer_model::{Channel, ChannelChange, GuildId};
use gpui_kit::{AsyncApp, Entity};
use serde_json::json;

use super::app::{active_chat, run, select_channel};
use crate::shell::main_view::MainView;

fn change(change: ChannelChange, main: &Entity<MainView>, cx: &mut AsyncApp) {
    let guild: GuildId = serde_json::from_value(json!("1")).unwrap();
    cx.update(|cx| {
        main.update(cx, |main, cx| {
            main.apply_live_for_test(GatewayEvent::GuildChannels(guild, change), cx);
        });
    });
}

fn named(id: &str, name: &str) -> Channel {
    serde_json::from_value(json!({"id": id, "type": 0, "name": name, "guild_id": "1"})).unwrap()
}

#[test]
fn a_renamed_channel_renames_its_open_and_kept_chats() {
    run(async |fixture, cx| {
        let main = &fixture.main;
        select_channel("10", "alpha", main, cx);
        let kept = cx.update(|cx| active_chat(main, cx).clone());
        select_channel("20", "beta", main, cx);

        let renamed = vec![named("10", "first"), named("20", "second")];
        change(ChannelChange::Upserted(renamed), main, cx);

        cx.update(|cx| {
            assert_eq!(active_chat(main, cx).read(cx).name(), "second");
            assert_eq!(kept.read(cx).name(), "first");
        });
        Ok(())
    });
}

#[test]
fn a_deleted_channel_closes_only_its_own_chat() {
    run(async |fixture, cx| {
        let main = &fixture.main;
        select_channel("10", "alpha", main, cx);

        change(ChannelChange::Removed(named("20", "beta").id), main, cx);
        cx.update(|cx| assert_eq!(active_chat(main, cx).read(cx).name(), "alpha"));

        change(ChannelChange::Removed(named("10", "alpha").id), main, cx);
        cx.update(|cx| assert!(main.read(cx).active_chat_for_test().is_none()));
        Ok(())
    });
}
