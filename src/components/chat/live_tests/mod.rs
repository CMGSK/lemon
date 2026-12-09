mod animation_bench;
mod fake_server;
mod send_queue_test;

use gpui_kit::{App, AsyncApp, Entity};
use serde_json::json;

use super::ChannelView;
use crate::api::ChannelKind;
use crate::components::channel_list::ChannelSelected;
use crate::components::main_view::MainView;

pub fn select_channel(id: &str, name: &'static str, main: &Entity<MainView>, cx: &mut AsyncApp) {
    let channel = ChannelSelected {
        id: serde_json::from_value(json!(id)).unwrap(),
        kind: ChannelKind::Text,
        name: name.into(),
        bitrate: None,
    };
    cx.update(|cx| {
        main.update(cx, |main, cx| main.select_channel_for_test(channel, cx));
    });
}

pub fn active_chat<'a>(main: &Entity<MainView>, cx: &'a App) -> &'a Entity<ChannelView> {
    main.read(cx)
        .active_chat_for_test()
        .expect("no active chat")
}
