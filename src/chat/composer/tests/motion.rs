use gpui_kit::base::Root;
use gpui_kit::{AppContext as _, Bounds, Entity, Pixels, TestAppContext, VisualTestContext};

use crate::chat::composer::reply::REPLY_ROOM;
use crate::chat::composer::{Composer, Replying};
use crate::settings::AppSettings;
use fluxer_model::{AttachmentLimits, MessageId};
use lemon_theme::motion;

fn composer(cx: &mut TestAppContext) -> (Entity<Composer>, &mut VisualTestContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        AppSettings::default().install(cx);
    });
    let mut composer = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| Composer::new("Message", AttachmentLimits::default(), window, cx));
        composer = Some(view.clone());
        Root::new(view, window, cx)
    });
    (composer.unwrap(), cx)
}

fn reply(composer: &Entity<Composer>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        composer.update(cx, |composer, cx| {
            let replying = Replying {
                id: MessageId::new(1),
                author: "kit".into(),
                mention: Some(true),
            };
            composer.reply_to(replying, window, cx);
        });
    });
}

fn bar(cx: &mut VisualTestContext) -> Option<Bounds<Pixels>> {
    cx.update(|window, cx| {
        window.simulate_next_frame(cx);
        window.draw(cx).clear(cx);
    });
    cx.debug_bounds("composer-reply")
}

#[gpui_kit::test]
fn the_reply_bar_opens_and_closes_over_its_whole_height(cx: &mut TestAppContext) {
    let (composer, cx) = composer(cx);
    cx.update(|_, cx| cx.set_reduce_motion(false));
    assert!(bar(cx).is_none());
    reply(&composer, cx);
    assert_eq!(bar(cx).unwrap().size.height, gpui_kit::px(0.));
    cx.executor().advance_clock(motion::STANDARD);
    assert_eq!(bar(cx).unwrap().size.height, REPLY_ROOM);

    composer.update(cx, |composer, cx| composer.set_reply(None, cx));
    bar(cx);
    cx.executor()
        .advance_clock(motion::leaving(motion::STANDARD) / 2);
    let height = bar(cx).unwrap().size.height;
    assert!(height > gpui_kit::px(0.) && height < REPLY_ROOM);
    cx.executor().advance_clock(motion::STANDARD);
    assert!(bar(cx).is_none());
    bar(cx);
    let asked = cx.update(|window, cx| window.simulate_next_frame(cx));
    assert_eq!(asked, 0);
}

#[gpui_kit::test]
fn without_animations_the_reply_bar_comes_and_goes_at_once(cx: &mut TestAppContext) {
    let (composer, cx) = composer(cx);
    cx.update(|_, cx| cx.set_reduce_motion(true));
    reply(&composer, cx);
    assert_eq!(bar(cx).unwrap().size.height, REPLY_ROOM);
    composer.update(cx, |composer, cx| composer.set_reply(None, cx));
    assert!(bar(cx).is_none());
}
