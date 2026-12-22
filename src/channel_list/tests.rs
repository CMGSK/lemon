use std::sync::Arc;

use gpui_kit::{AppContext as _, Entity, Pixels, TestAppContext, VisualTestContext, px};

use super::bench::{big_guild, make_tree, make_voice_state};
use super::{ChannelList, GuildView};
use crate::call::members::VoiceMembers;
use crate::context_menu::CurrentUser;
use crate::settings::AppSettings;
use crate::widgets::loadable::Loadable;
use fluxer_client::Media;
use fluxer_model::{ChannelId, UserId};
use lemon_theme::motion;

const ROW: Pixels = px(30.);

fn open(
    cx: &mut TestAppContext,
) -> (
    Entity<ChannelList>,
    Entity<VoiceMembers>,
    ChannelId,
    &mut VisualTestContext,
) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        AppSettings::default().install(cx);
        cx.set_global(CurrentUser(UserId::new(1)));
        cx.set_reduce_motion(false);
    });
    let (tree, voice_channels) = make_tree(1, 10);
    let voice = cx.new(|_| VoiceMembers::default());
    let (list, cx) = cx.add_window_view(|_, cx| {
        let mut list = ChannelList::new(voice.clone(), media(), cx);
        let tree = Loadable::Loaded(Arc::new(tree));
        list.guild = Some(GuildView::new(&big_guild(), tree, None));
        list.rebuild_rows(cx);
        list
    });
    (list, voice, voice_channels[0], cx)
}

fn media() -> Media {
    Media::new("https://media.example.test").unwrap()
}

fn be_in(
    channel: Option<ChannelId>,
    name: &str,
    voice: &Entity<VoiceMembers>,
    cx: &mut VisualTestContext,
) {
    let state = make_voice_state(1, channel.map(|id| id.get()), name, 7, name);
    voice.update(cx, |voice, cx| voice.apply(state, &media(), cx));
}

fn frame(list: &Entity<ChannelList>, cx: &mut VisualTestContext) -> (Pixels, usize) {
    cx.run_until_parked();
    let asked = cx.update(|window, cx| {
        let asked = window.simulate_next_frame(cx);
        window.draw(cx).clear(cx);
        asked
    });
    let height = list.read_with(cx, |list, _| {
        let guild = list.guild.as_ref().unwrap();
        (0..guild.rows.len())
            .filter_map(|at| guild.list_state.bounds_for_item(at))
            .fold(px(0.), |sum, bounds| sum + bounds.size.height)
    });
    (height, asked)
}

fn settle(list: &Entity<ChannelList>, cx: &mut VisualTestContext) -> Pixels {
    cx.executor().advance_clock(motion::STANDARD * 2);
    for _ in 0..4 {
        frame(list, cx);
    }
    let (height, asked) = frame(list, cx);
    assert_eq!(asked, 0);
    height
}

#[gpui_kit::test]
fn people_joining_and_leaving_voice_open_and_close_their_row(cx: &mut TestAppContext) {
    let (list, voice, channel, cx) = open(cx);
    let empty = settle(&list, cx);

    be_in(Some(channel), "ann", &voice, cx);
    assert!(frame(&list, cx).0 < empty + ROW / 2.);
    assert_eq!(settle(&list, cx), empty + ROW);

    be_in(None, "ann", &voice, cx);
    assert!(frame(&list, cx).0 > empty + ROW / 2.);
    cx.executor()
        .advance_clock(motion::leaving(motion::STANDARD) / 3);
    let (closing, _) = frame(&list, cx);
    assert!(closing > empty && closing < empty + ROW);
    assert_eq!(settle(&list, cx), empty);
}

#[gpui_kit::test]
fn without_animations_people_come_and_go_at_once(cx: &mut TestAppContext) {
    let (list, voice, channel, cx) = open(cx);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    let empty = settle(&list, cx);
    be_in(Some(channel), "ann", &voice, cx);
    assert_eq!(frame(&list, cx).0, empty + ROW);
    be_in(None, "ann", &voice, cx);
    assert_eq!(frame(&list, cx).0, empty);
}
