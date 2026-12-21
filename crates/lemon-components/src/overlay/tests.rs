use std::time::Duration;

use gpui_kit::{
    AnyView, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render,
    TestAppContext, VisualTestContext, Window, div,
};

use super::{Appear, Leaving};
use lemon_theme::motion;

struct Popup {
    appear: Appear,
    drawn: Vec<f32>,
}

impl Render for Popup {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.drawn.push(self.appear.progress(window, cx));
        div()
    }
}

struct Host {
    open: Option<AnyView>,
    leaving: Leaving,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .children(self.leaving.view())
            .children(self.open.clone())
    }
}

fn open(cx: &mut TestAppContext) -> (Entity<Host>, Entity<Popup>, &mut VisualTestContext) {
    let popup = cx.new(|cx| Popup {
        appear: Appear::new(motion::STANDARD, cx),
        drawn: Vec::new(),
    });
    let shown = popup.clone();
    let (host, cx) = cx.add_window_view(move |_, _| Host {
        open: Some(shown.into()),
        leaving: Leaving::default(),
    });
    (host, popup, cx)
}

fn close(host: &Entity<Host>, popup: &Entity<Popup>, cx: &mut VisualTestContext) {
    host.update(cx, |host, cx| {
        let appear = popup.read(cx).appear.clone();
        if let Some(view) = host.open.take() {
            host.leaving
                .play(view, &appear, |host| &mut host.leaving, cx);
        }
        cx.notify();
    });
}

fn shown(popup: &Entity<Popup>, cx: &mut VisualTestContext) -> f32 {
    cx.update(|window, cx| {
        window.simulate_next_frame(cx);
        window.draw(cx).clear(cx);
        *popup.read(cx).drawn.last().unwrap()
    })
}

fn is_drawn(host: &Entity<Host>, cx: &mut VisualTestContext) -> bool {
    host.read_with(cx, |host, _| host.leaving.view().is_some())
}

#[gpui_kit::test]
fn a_closed_popup_fades_out_and_is_then_dropped(cx: &mut TestAppContext) {
    let (host, popup, cx) = open(cx);
    cx.executor().advance_clock(motion::STANDARD);
    assert_eq!(shown(&popup, cx), 1.);
    let asked = cx.update(|window, cx| window.simulate_next_frame(cx));
    assert_eq!(asked, 0);

    close(&host, &popup, cx);
    let leaving = motion::leaving(motion::STANDARD);
    cx.executor().advance_clock(leaving / 2);
    let halfway = shown(&popup, cx);
    assert!(halfway > 0. && halfway < 1.);
    assert!(is_drawn(&host, cx));

    cx.executor().advance_clock(leaving);
    cx.run_until_parked();
    assert!(!is_drawn(&host, cx));
    let weak = popup.downgrade();
    drop(popup);
    cx.run_until_parked();
    assert!(weak.upgrade().is_none());
}

#[gpui_kit::test]
fn closing_early_goes_back_from_where_it_was(cx: &mut TestAppContext) {
    let (host, popup, cx) = open(cx);
    cx.executor().advance_clock(Duration::from_millis(30));
    let there = shown(&popup, cx);
    assert!(there < 1.);
    close(&host, &popup, cx);
    assert_eq!(shown(&popup, cx), there);
}

#[gpui_kit::test]
fn without_animations_it_goes_at_once(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let (host, popup, cx) = open(cx);
    assert_eq!(shown(&popup, cx), 1.);
    close(&host, &popup, cx);
    assert!(!is_drawn(&host, cx));
}
