mod report;
mod slow_moments;

use std::time::{Duration, Instant};

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::profiler::FrameDurationSnapshot;
use gpui_kit::*;

use self::report::report;
use self::slow_moments::{SlowMoment, SlowMoments};
use crate::widgets::save_file::{save_file, show_error};
use lemon_components::button::IconButton;
use lemon_theme::surface::raised;
use lemon_theme::tokens::{GUTTER, Radius, TextSize, Tokens};

const SAMPLE_INTERVAL: Duration = Duration::from_millis(250);
const HISTORY_BARS: usize = 48;
const GRAPH_MAX_MS: f32 = 34.0;
const GRAPH_HEIGHT: f32 = 32.0;
const MOMENTS_SHOWN: usize = 3;

const INTERVAL: &str = "Interval p50/95/max";
const DRAW: &str = "Draw CPU p50/95/max";
const LATENCY: &str = "Dirty→Present p95";

pub(crate) struct PerfHud {
    baseline: FrameDurationSnapshot,
    previous: FrameDurationSnapshot,
    previous_at: Instant,
    live_fps: Option<f32>,
    frame_count: SharedString,
    present_line: SharedString,
    draw_line: SharedString,
    latency_line: SharedString,
    history: [f32; HISTORY_BARS],
    history_len: usize,
    slow: SlowMoments,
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
            previous: initial,
            previous_at: Instant::now(),
            live_fps: None,
            frame_count: "0 frames".into(),
            present_line: "—".into(),
            draw_line: "—".into(),
            latency_line: "—".into(),
            history: [0.0; HISTORY_BARS],
            history_len: 0,
            slow: SlowMoments::new(cx),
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

        let active_draws = delta_draw.len();
        if !delta_present.is_empty() {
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

        self.recompute_summary(&current);
        self.slow.collect();
        self.previous = current;
        self.previous_at = now;
        cx.notify();
    }

    fn recompute_summary(&mut self, current: &FrameDurationSnapshot) {
        let mut present = current.present_interval_histogram.clone();
        let _ = present.subtract(&self.baseline.present_interval_histogram);
        let mut draw = current.draw_duration_histogram.clone();
        let _ = draw.subtract(&self.baseline.draw_duration_histogram);
        let mut d2p = current.dirty_to_present_histogram.clone();
        let _ = d2p.subtract(&self.baseline.dirty_to_present_histogram);

        self.frame_count = format!("{} frames", draw.len()).into();
        self.present_line = if !present.is_empty() {
            format!(
                "{:.1} / {:.1} / {:.1} ms",
                ns_to_ms(present.value_at_quantile(0.5) as f64),
                ns_to_ms(present.value_at_quantile(0.95) as f64),
                ns_to_ms(present.max() as f64),
            )
            .into()
        } else {
            "—".into()
        };
        self.draw_line = if !draw.is_empty() {
            format!(
                "{:.2} / {:.2} / {:.2} ms",
                ns_to_ms(draw.value_at_quantile(0.5) as f64),
                ns_to_ms(draw.value_at_quantile(0.95) as f64),
                ns_to_ms(draw.max() as f64),
            )
            .into()
        } else {
            "—".into()
        };
        self.latency_line = if !d2p.is_empty() {
            format!("{:.1} ms", ns_to_ms(d2p.value_at_quantile(0.95) as f64)).into()
        } else {
            "—".into()
        };
    }

    fn push_bar(&mut self, ms: f32) {
        if self.history_len < HISTORY_BARS {
            self.history[self.history_len] = ms;
            self.history_len += 1;
        } else {
            self.history.copy_within(1.., 0);
            self.history[HISTORY_BARS - 1] = ms;
        }
    }

    fn reset(&mut self, window: &Window, cx: &mut Context<Self>) {
        let snap = window.frame_duration_snapshot();
        self.baseline = snap.clone();
        self.previous = snap;
        self.previous_at = Instant::now();
        self.live_fps = None;
        self.frame_count = "0 frames".into();
        self.present_line = "—".into();
        self.draw_line = "—".into();
        self.latency_line = "—".into();
        self.history_len = 0;
        self.slow = SlowMoments::new(cx);
        cx.notify();
    }

    fn save_report(&self, window: &Window, cx: &App) {
        let text = report(
            &[
                ("Frames", &self.frame_count),
                (INTERVAL, &self.present_line),
                (DRAW, &self.draw_line),
                (LATENCY, &self.latency_line),
            ],
            &self.slow,
        );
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
        let t = Tokens::get(cx);
        let mono = cx.theme().mono_font_family.clone();

        let (fps_text, fps_color) = match self.live_fps {
            Some(fps) if fps >= 55.0 => (SharedString::from(format!("{fps:.0} FPS")), t.online),
            Some(fps) if fps >= 35.0 => {
                (SharedString::from(format!("{fps:.0} FPS")), t.accent_text)
            }
            Some(fps) => (SharedString::from(format!("{fps:.0} FPS")), t.danger),
            None => (SharedString::from("Idle"), t.ink_muted),
        };

        let metric_row = |label: &'static str, value: SharedString| {
            h_flex()
                .justify_between()
                .gap(px(12.))
                .text_size(TextSize::Caption)
                .child(div().text_color(t.ink_faint).child(label))
                .child(
                    div()
                        .font_family(mono.clone())
                        .text_color(t.ink)
                        .child(value),
                )
        };

        let history = self.history;
        let history_len = self.history_len;
        let bar_radius = px(1.5);
        let (online, accent, danger, hairline) = (t.online, t.accent, t.danger, t.hairline);
        let graph = div()
            .w_full()
            .h(px(GRAPH_HEIGHT))
            .px(px(6.))
            .py(px(4.))
            .rounded(t.radius(Radius::Chip))
            .bg(t.well)
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        let width = f32::from(bounds.size.width);
                        let height = f32::from(bounds.size.height);
                        if width <= 0.0 || height <= 0.0 {
                            return;
                        }
                        let gap = 2.0_f32;
                        let total_gap = gap * (HISTORY_BARS - 1) as f32;
                        let bar_w = ((width - total_gap) / HISTORY_BARS as f32).max(1.0);
                        let offset = HISTORY_BARS.saturating_sub(history_len);
                        let origin_x = f32::from(bounds.origin.x);
                        let origin_y = f32::from(bounds.origin.y);

                        for i in 0..HISTORY_BARS {
                            let (bar_h, color) = match i.checked_sub(offset) {
                                Some(idx) if idx < history_len => {
                                    let ms = history[idx];
                                    let frac = (ms / GRAPH_MAX_MS).clamp(0.08, 1.0);
                                    let color = if ms <= 10.0 {
                                        online
                                    } else if ms <= 18.5 {
                                        accent
                                    } else {
                                        danger
                                    };
                                    (height * frac, color)
                                }
                                _ => (2.0, hairline),
                            };
                            let x = origin_x + i as f32 * (bar_w + gap);
                            let y = origin_y + height - bar_h;
                            let bar = Bounds::new(point(px(x), px(y)), size(px(bar_w), px(bar_h)));
                            window.paint_quad(fill(bar, color).corner_radii(bar_radius));
                        }
                    },
                )
                .size_full(),
            );

        let reset = IconButton::new("perf-hud-reset", IconName::RotateCcw, "Reset frame metrics")
            .small()
            .on_click(cx.listener(|this, _, window, cx| this.reset(window, cx)));

        let save = IconButton::new("perf-hud-save", IconName::Download, "Save report")
            .small()
            .on_click(cx.listener(|this, _, window, cx| this.save_report(window, cx)));

        let recent: Vec<_> = self.slow.iter().rev().take(MOMENTS_SHOWN).collect();
        let slow = v_flex()
            .gap(px(3.))
            .child(metric_row(
                "Slow moments",
                self.slow.count().to_string().into(),
            ))
            .children(recent.into_iter().map(|moment| slow_row(moment, &mono, t)));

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
                                    .text_size(TextSize::Label)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(fps_color)
                                    .child(fps_text),
                            )
                            .child(
                                div()
                                    .font_family(mono.clone())
                                    .text_size(TextSize::Micro)
                                    .text_color(t.ink_faint)
                                    .child(self.frame_count.clone()),
                            ),
                    )
                    .child(h_flex().gap(px(4.)).child(save).child(reset)),
            )
            .child(graph)
            .child(
                v_flex()
                    .gap(px(3.))
                    .child(metric_row(INTERVAL, self.present_line.clone()))
                    .child(metric_row(DRAW, self.draw_line.clone()))
                    .child(metric_row(LATENCY, self.latency_line.clone())),
            )
            .child(slow);

        div()
            .absolute()
            .bottom(px(GUTTER + 70.))
            .right(px(GUTTER + 12.))
            .child(card)
    }
}

fn slow_row(moment: &SlowMoment, mono: &SharedString, t: &Tokens) -> impl IntoElement {
    h_flex()
        .gap(px(8.))
        .text_size(TextSize::Caption)
        .child(
            div()
                .w(px(52.))
                .flex_none()
                .font_family(mono.clone())
                .text_color(t.danger)
                .child(moment.took.clone()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(t.ink)
                .child(moment.cause.clone()),
        )
        .child(
            div()
                .flex_none()
                .font_family(mono.clone())
                .text_color(t.ink_faint)
                .child(moment.at.clone()),
        )
}

fn ns_to_ms(nanos: f64) -> f32 {
    (nanos / 1_000_000.0) as f32
}
