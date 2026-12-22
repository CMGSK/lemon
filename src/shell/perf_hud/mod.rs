mod card;
mod pacing;
mod report;
mod slow_moments;
mod usage;

use std::time::Duration;

use gpui_kit::*;

use self::pacing::Pacing;
use self::report::report;
use self::slow_moments::SlowMoments;
use self::usage::{Counters, Usage};
use crate::widgets::save_file::{save_file, show_error};
use lemon_theme::tokens::GUTTER;

const FRAMES_EVERY: Duration = Duration::from_millis(250);
const USAGE_EVERY: Duration = Duration::from_secs(1);
const COMPOSER: f32 = 70.;

pub(crate) struct PerfHud {
    pacing: Pacing,
    usage: Usage,
    slow: SlowMoments,
    collapsed: bool,
    scroll: ScrollHandle,
    _tasks: [Task<()>; 2],
}

impl PerfHud {
    pub(crate) fn new(cx: &mut Context<Self>) -> Self {
        let frames = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(FRAMES_EVERY).await;
                if this.update(cx, Self::collect_frames).is_err() {
                    break;
                }
            }
        });
        let usage = cx.spawn(async move |this, cx| {
            loop {
                let counters = cx.background_spawn(async { Counters::read() }).await;
                let record = |this: &mut Self, _: &mut Context<Self>| {
                    this.usage.record(counters, this.pacing.frames());
                };
                if this.update(cx, record).is_err() {
                    break;
                }
                cx.background_executor().timer(USAGE_EVERY).await;
            }
        });
        Self {
            pacing: Pacing::new(cx),
            usage: Usage::default(),
            slow: SlowMoments::new(cx),
            collapsed: false,
            scroll: ScrollHandle::new(),
            _tasks: [frames, usage],
        }
    }

    fn collect_frames(&mut self, cx: &mut Context<Self>) {
        self.pacing.collect();
        self.slow.collect();
        cx.notify();
    }

    fn reset(&mut self, cx: &mut Context<Self>) {
        self.pacing = Pacing::new(cx);
        self.usage = Usage::default();
        self.slow = SlowMoments::new(cx);
        cx.notify();
    }

    fn save_report(&self, window: &Window, cx: &App) {
        let text = report(&self.pacing, &self.usage, &self.slow);
        window
            .spawn(cx, async move |cx| {
                let saved = save_file("lemon-performance.txt", text.into_bytes(), cx).await;
                if let Err(error) = saved {
                    show_error(cx, "Couldn't save the report", &error).await;
                }
            })
            .detach();
    }
}

impl Render for PerfHud {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .absolute()
            .top(px(GUTTER))
            .bottom(px(GUTTER + COMPOSER))
            .right(px(GUTTER + 12.))
            .flex()
            .flex_col()
            .justify_end()
            .child(self.card(cx))
    }
}
