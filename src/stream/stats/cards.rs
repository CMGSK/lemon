use std::collections::VecDeque;

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

use super::format::{bitrate, known, lost, ms, resolution};
use super::history::{HISTORY_LEN, StatsHistory};
use super::mono;
use lemon_theme::tokens::{Radius, TextSize, Tokens};
use lemon_voice::{StreamStats, VideoStats};

const SPARK_HEIGHT: f32 = 28.;

struct Metric<'a> {
    title: &'static str,
    value: Option<String>,
    value_color: Option<Hsla>,
    subtitle: String,
    samples: &'a VecDeque<f64>,
    scale: f64,
    bar_color: fn(f64, &Tokens) -> Hsla,
}

impl Metric<'_> {
    fn render(self, cx: &App) -> Div {
        let color = self.value_color.unwrap_or(Tokens::get(cx).ink_muted);
        card(cx)
            .child(card_header(self.title, self.subtitle, cx))
            .child(
                div()
                    .truncate()
                    .text_size(TextSize::Title)
                    .line_height(px(20.))
                    .font_family(mono(cx))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(color)
                    .child(known(self.value)),
            )
            .child(sparkline(
                self.samples,
                HISTORY_LEN,
                self.scale,
                self.bar_color,
                cx,
            ))
    }
}

pub(super) fn frame_rate(video: Option<&VideoStats>, history: &StatsHistory, cx: &App) -> Div {
    let t = Tokens::get(cx);
    let shown = video.and_then(|v| v.shown_fps.or(v.decoded_fps));
    let received = video.and_then(|v| v.received_fps);
    Metric {
        title: "Frame rate",
        value: shown.map(|fps| format!("{fps:.0} fps")),
        value_color: shown.map(|shown| match received {
            Some(received) if received > 5. && shown < received * 0.75 => t.danger,
            _ if shown < 20. => t.idle,
            _ => t.online,
        }),
        subtitle: known(video.and_then(|v| v.resolution).map(resolution)),
        samples: &history.fps,
        scale: fps_scale(&history.fps),
        bar_color: fps_color,
    }
    .render(cx)
}

pub(super) fn bit_rate(stats: Option<&StreamStats>, history: &StatsHistory, cx: &App) -> Div {
    let video = stats.and_then(|stats| stats.video.as_ref());
    let audio = stats.and_then(|stats| stats.audio.as_ref());
    Metric {
        title: "Bitrate",
        value: video.and_then(|v| v.bitrate).map(bitrate),
        value_color: Some(Tokens::get(cx).accent_text),
        subtitle: audio.and_then(|a| a.bitrate).map_or_else(
            || "no audio".to_owned(),
            |bits| format!("audio {}", bitrate(bits)),
        ),
        samples: &history.bitrate_mbps,
        scale: peak(&history.bitrate_mbps, 2.),
        bar_color: |_, t| t.accent_text,
    }
    .render(cx)
}

pub(super) fn decode_latency(video: Option<&VideoStats>, history: &StatsHistory, cx: &App) -> Div {
    let decode = video.and_then(|v| v.decode_ms);
    Metric {
        title: "Decode latency",
        value: decode.map(ms),
        value_color: decode.map(|decode| decode_color(decode, Tokens::get(cx))),
        subtitle: format!("conv {}", known(video.and_then(|v| v.convert_ms).map(ms))),
        samples: &history.decode_ms,
        scale: peak(&history.decode_ms, 32.),
        bar_color: decode_color,
    }
    .render(cx)
}

pub(super) fn jitter(stats: Option<&StreamStats>, history: &StatsHistory, cx: &App) -> Div {
    let jitter = stats.and_then(|stats| Some(stats.video.as_ref()?.jitter_ms));
    let round_trip = stats.and_then(|stats| stats.connection.as_ref()?.rtt_ms);
    Metric {
        title: "Jitter",
        value: jitter.map(ms),
        value_color: jitter.map(|jitter| jitter_color(jitter, Tokens::get(cx))),
        subtitle: format!(
            "RTT {}",
            known(round_trip.map(|rtt| format!("{rtt:.0} ms")))
        ),
        samples: &history.jitter_ms,
        scale: peak(&history.jitter_ms, 25.),
        bar_color: jitter_color,
    }
    .render(cx)
}

pub(super) fn losses(video: Option<&VideoStats>, cx: &App) -> Div {
    let t = Tokens::get(cx);
    let tint = |bad: Option<bool>, color| if bad == Some(true) { color } else { t.ink };
    h_flex()
        .gap(px(6.))
        .child(counter_chip(
            "Dropped",
            known(video.map(|v| v.frames_dropped.to_string())),
            tint(video.map(|v| v.frames_dropped > 0), t.idle),
            cx,
        ))
        .child(counter_chip(
            "Freezes",
            known(video.map(|v| format!("{} ({:.1}s)", v.freezes, v.freeze_duration))),
            tint(video.map(|v| v.freezes > 0), t.danger),
            cx,
        ))
        .child(counter_chip(
            "Packet loss",
            known(video.map(|v| lost(v.packets_lost, v.loss_percent))),
            tint(video.map(|v| v.packets_lost > 0), t.idle),
            cx,
        ))
}

pub(super) fn fps_color(fps: f64, t: &Tokens) -> Hsla {
    if fps < 18. {
        t.danger
    } else if fps < 28. {
        t.idle
    } else {
        t.online
    }
}

fn decode_color(ms: f64, t: &Tokens) -> Hsla {
    rising(ms, 28., 50., t)
}

fn jitter_color(ms: f64, t: &Tokens) -> Hsla {
    rising(ms, 15., 35., t)
}

fn rising(value: f64, warn: f64, bad: f64, t: &Tokens) -> Hsla {
    if value >= bad {
        t.danger
    } else if value >= warn {
        t.idle
    } else {
        t.online
    }
}

pub(super) fn fps_scale<'a>(samples: impl IntoIterator<Item = &'a f64>) -> f64 {
    peak(samples, 60.)
}

fn peak<'a>(samples: impl IntoIterator<Item = &'a f64>, least: f64) -> f64 {
    samples.into_iter().copied().fold(least, f64::max)
}

pub(super) fn card(cx: &App) -> Div {
    let t = Tokens::get(cx);
    v_flex()
        .flex_1()
        .min_w_0()
        .p(px(10.))
        .gap(px(6.))
        .rounded(t.radius(Radius::Control))
        .bg(t.well)
        .shadow(vec![t.edge()])
}

pub(super) fn card_header(title: &'static str, subtitle: String, cx: &App) -> Div {
    let t = Tokens::get(cx);
    h_flex()
        .items_baseline()
        .justify_between()
        .gap(px(6.))
        .child(
            div()
                .text_size(TextSize::Micro)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.ink_faint)
                .child(title),
        )
        .child(
            div()
                .truncate()
                .text_size(TextSize::Micro)
                .font_family(mono(cx))
                .text_color(t.ink_muted)
                .child(subtitle),
        )
}

pub(super) fn sparkline(
    samples: &VecDeque<f64>,
    slots: usize,
    scale_max: f64,
    color: fn(f64, &Tokens) -> Hsla,
    cx: &App,
) -> Div {
    let t = Tokens::get(cx);
    let shown = samples.len().min(slots);
    let bar_r = px(2.);
    let empty_bar = t.ink.opacity(0.08);
    let scale_max = scale_max.max(f64::EPSILON);

    h_flex()
        .w_full()
        .h(px(SPARK_HEIGHT))
        .items_end()
        .gap(px(1.5))
        .children(
            (shown..slots).map(move |_| div().flex_1().h(px(2.)).rounded(bar_r).bg(empty_bar)),
        )
        .children(samples.iter().skip(samples.len() - shown).map(|&sample| {
            let ratio = (sample / scale_max).clamp(0.0, 1.0) as f32;
            div()
                .flex_1()
                .h(px((ratio * SPARK_HEIGHT).max(2.5)))
                .rounded(bar_r)
                .bg(color(sample, t).opacity(0.85))
        }))
}

fn counter_chip(label: &'static str, value: String, value_color: Hsla, cx: &App) -> Div {
    let t = Tokens::get(cx);
    v_flex()
        .flex_1()
        .min_w_0()
        .px(px(9.))
        .py(px(7.))
        .gap(px(2.))
        .rounded(t.radius(Radius::Control))
        .bg(t.well)
        .shadow(vec![t.edge()])
        .child(
            div()
                .text_size(TextSize::Micro)
                .font_weight(FontWeight::MEDIUM)
                .text_color(t.ink_faint)
                .child(label),
        )
        .child(
            div()
                .truncate()
                .text_size(TextSize::Caption)
                .font_family(mono(cx))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(value_color)
                .child(value),
        )
}
