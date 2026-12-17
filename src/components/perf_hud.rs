//! Floating performance metrics HUD backed by `gpui-fast`'s engine-level
//! frame profiler (`window.frame_duration_snapshot()`).
//!
//! Samples at 4 Hz only while visible so the HUD itself doesn't spin the
//! render loop or skew the scroll frame times it measures.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::profiler::FrameDurationSnapshot;
use gpui_kit::*;

use crate::design::surface::{Tip as _, icon_button, raised};
use crate::design::tokens::{GUTTER, Tokens};

const SAMPLE_INTERVAL: Duration = Duration::from_millis(250);
const HISTORY_BARS: usize = 48;
/// Bars clamp at 34ms (~30 FPS) so 8ms (120Hz) and 16.7ms (60Hz) stay readable.
const GRAPH_MAX_MS: f32 = 34.0;
const GRAPH_HEIGHT: f32 = 32.0;

pub(crate) struct PerfHud {
    baseline: FrameDurationSnapshot,
    previous: FrameDurationSnapshot,
    previous_at: Instant,
    latest: FrameDurationSnapshot,
    /// Instantaneous FPS over the most recent active sample window, or `None`
    /// when no frames were presented (idle).
    live_fps: Option<f32>,
    /// Most recent active frame-interval average (ms), for the sparkline.
    history: VecDeque<f32>,
    _ticker: Task<()>,
}

impl PerfHud {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let initial = window.frame_duration_snapshot();
        let ticker = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(SAMPLE_INTERVAL).await;
                let keep = this
                    .update_in(cx, |this, window, cx| this.sample(window, cx))
                    .is_ok();
                if !keep {
                    break;
                }
            }
        });
        Self {
            baseline: initial.clone(),
            previous: initial.clone(),
            previous_at: Instant::now(),
            latest: initial,
            live_fps: None,
            history: VecDeque::with_capacity(HISTORY_BARS),
            _ticker: ticker,
        }
    }

    fn sample(&mut self, window: &Window, cx: &mut Context<Self>) {
        let now = Instant::now();
        let elapsed = now
            .saturating_duration_since(self.previous_at)
            .as_secs_f32();
        let current = window.frame_duration_snapshot();

        let mut delta_present = current.present_interval_histogram.clone();
        let _ = delta_present.subtract(&self.previous.present_interval_histogram);
        let mut delta_draw = current.draw_duration_histogram.clone();
        let _ = delta_draw.subtract(&self.previous.draw_duration_histogram);

        // One frame every 250ms is the HUD's own refresh when idle.
        let active_draws = delta_draw.len();
        if delta_present.len() > 0 {
            let avg_ms = ns_to_ms(delta_present.mean());
            self.live_fps = (avg_ms > 0.05).then(|| (1000.0 / avg_ms).min(999.0));
            self.push_bar(avg_ms);
        } else if active_draws > 1 && elapsed > 0.05 {
            let fps = (active_draws as f32 / elapsed).min(999.0);
            self.live_fps = Some(fps);
            self.push_bar(1000.0 / fps);
        } else {
            self.live_fps = None;
        }

        self.previous = current.clone();
        self.previous_at = now;
        self.latest = current;
        cx.notify();
    }

    fn push_bar(&mut self, ms: f32) {
        if self.history.len() >= HISTORY_BARS {
            self.history.pop_front();
        }
        self.history.push_back(ms);
    }

    fn reset(&mut self, window: &Window, cx: &mut Context<Self>) {
        let snap = window.frame_duration_snapshot();
        self.baseline = snap.clone();
        self.previous = snap.clone();
        self.previous_at = Instant::now();
        self.latest = snap;
        self.live_fps = None;
        self.history.clear();
        cx.notify();
    }
}

impl Render for PerfHud {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Tokens::get(cx);
        let mono = cx.theme().mono_font_family.clone();

        let mut present = self.latest.present_interval_histogram.clone();
        let _ = present.subtract(&self.baseline.present_interval_histogram);
        let mut draw = self.latest.draw_duration_histogram.clone();
        let _ = draw.subtract(&self.baseline.draw_duration_histogram);
        let mut d2p = self.latest.dirty_to_present_histogram.clone();
        let _ = d2p.subtract(&self.baseline.dirty_to_present_histogram);

        let (fps_text, fps_color) = match self.live_fps {
            Some(fps) if fps >= 55.0 => (format!("{fps:.0} FPS"), t.online),
            Some(fps) if fps >= 35.0 => (format!("{fps:.0} FPS"), t.accent_text),
            Some(fps) => (format!("{fps:.0} FPS"), t.danger),
            None => ("Idle".to_owned(), t.ink_muted),
        };

        let metric_row = |label: &'static str, value: String| {
            h_flex()
                .justify_between()
                .gap(px(12.))
                .text_size(px(11.5))
                .child(div().text_color(t.ink_faint).child(label))
                .child(
                    div()
                        .font_family(mono.clone())
                        .text_color(t.ink)
                        .child(value),
                )
        };

        let present_line = if present.len() > 0 {
            format!(
                "{:.1} / {:.1} / {:.1} ms",
                ns_to_ms(present.value_at_quantile(0.5) as f64),
                ns_to_ms(present.value_at_quantile(0.95) as f64),
                ns_to_ms(present.max() as f64),
            )
        } else {
            "—".to_owned()
        };

        let draw_line = if draw.len() > 0 {
            format!(
                "{:.2} / {:.2} / {:.2} ms",
                ns_to_ms(draw.value_at_quantile(0.5) as f64),
                ns_to_ms(draw.value_at_quantile(0.95) as f64),
                ns_to_ms(draw.max() as f64),
            )
        } else {
            "—".to_owned()
        };

        let latency_line = if d2p.len() > 0 {
            format!("{:.1} ms", ns_to_ms(d2p.value_at_quantile(0.95) as f64))
        } else {
            "—".to_owned()
        };

        let bar_radius = t.radius(1.5);
        let graph = h_flex()
            .w_full()
            .h(px(GRAPH_HEIGHT))
            .px(px(6.))
            .py(px(4.))
            .gap(px(2.))
            .items_end()
            .rounded(t.radius(6.))
            .bg(t.well)
            .children((0..HISTORY_BARS).map(|i| {
                let offset = HISTORY_BARS.saturating_sub(self.history.len());
                let sample = i.checked_sub(offset).and_then(|idx| self.history.get(idx));
                let Some(&ms) = sample else {
                    return div().flex_1().h(px(2.)).rounded(bar_radius).bg(t.hairline);
                };
                let frac = (ms / GRAPH_MAX_MS).clamp(0.08, 1.0);
                let color = if ms <= 10.0 {
                    t.online
                } else if ms <= 18.5 {
                    t.accent
                } else {
                    t.danger
                };
                div()
                    .flex_1()
                    .h(px((GRAPH_HEIGHT - 8.0) * frac))
                    .rounded(bar_radius)
                    .bg(color)
            }));

        let reset = icon_button("perf-hud-reset", IconName::RotateCcw, cx)
            .size(px(22.))
            .tip("Reset frame metrics")
            .on_click(cx.listener(|this, _, window, cx| this.reset(window, cx)));

        let card = raised(cx)
            .w(px(292.))
            .p(px(12.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(
                        h_flex()
                            .gap(px(8.))
                            .items_baseline()
                            .child(
                                div()
                                    .font_family(mono.clone())
                                    .text_size(px(14.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(fps_color)
                                    .child(fps_text),
                            )
                            .child(
                                div()
                                    .font_family(mono.clone())
                                    .text_size(px(11.))
                                    .text_color(t.ink_faint)
                                    .child(format!("{} frames", draw.len())),
                            ),
                    )
                    .child(reset),
            )
            .child(graph)
            .child(
                v_flex()
                    .gap(px(3.))
                    .child(metric_row("Interval p50/95/max", present_line))
                    .child(metric_row("Draw CPU p50/95/max", draw_line))
                    .child(metric_row("Dirty→Present p95", latency_line)),
            );

        div()
            .absolute()
            .bottom(px(GUTTER + 70.))
            .right(px(GUTTER + 12.))
            .child(card)
    }
}

fn ns_to_ms(nanos: f64) -> f32 {
    (nanos / 1_000_000.0) as f32
}
