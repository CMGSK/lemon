//! The decoder badge and the telemetry-driven "Stats for nerds" panel drawn
//! over a watched screen share.

use std::collections::VecDeque;

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::components::smooth_scroll::SmoothScroll;
use crate::design::surface::{Tip as _, plain_button, raised};
use crate::design::tokens::Tokens;
use crate::voice::stats::{StreamStats, VideoStats};
use crate::voice::types::TrackSid;

const UNKNOWN: &str = "—";
const HISTORY_LEN: usize = 36;
const SPARK_HEIGHT: f32 = 28.;

/// Rolling 1 Hz sample buffers powering the live sparklines in the stats panel.
#[derive(Default)]
pub struct StatsHistory {
    track_sid: Option<TrackSid>,
    pub(crate) fps: VecDeque<f64>,
    pub(crate) bitrate_mbps: VecDeque<f64>,
    pub(crate) decode_ms: VecDeque<f64>,
    pub(crate) jitter_ms: VecDeque<f64>,
}

impl StatsHistory {
    /// Records one stats sample. Switching tracks (or stopping the stream)
    /// resets the graphs so old stream history doesn't bleed into a new one.
    pub fn record(&mut self, stats: Option<&StreamStats>) {
        let Some(stats) = stats else {
            self.clear();
            return;
        };
        if self.track_sid.as_ref() != Some(&stats.track_sid) {
            self.clear();
            self.track_sid = Some(stats.track_sid.clone());
        }
        let Some(video) = stats.video.as_ref() else {
            return;
        };
        if let Some(fps) = video.shown_fps.or(video.decoded_fps) {
            push_sample(&mut self.fps, fps.max(0.));
        }
        if let Some(bps) = video.bitrate {
            push_sample(&mut self.bitrate_mbps, (bps / 1e6).max(0.));
        }
        if let Some(ms) = video.decode_ms {
            push_sample(&mut self.decode_ms, ms.max(0.));
        }
        push_sample(&mut self.jitter_ms, video.jitter_ms.max(0.));
    }

    fn clear(&mut self) {
        self.track_sid = None;
        self.fps.clear();
        self.bitrate_mbps.clear();
        self.decode_ms.clear();
        self.jitter_ms.clear();
    }
}

fn push_sample(buf: &mut VecDeque<f64>, value: f64) {
    if buf.len() == HISTORY_LEN {
        buf.pop_front();
    }
    buf.push_back(value);
}

fn decoder_kind(hardware: Option<bool>) -> &'static str {
    match hardware {
        Some(true) => "GPU",
        Some(false) => "CPU",
        None => UNKNOWN,
    }
}

fn short_codec(video: Option<&VideoStats>) -> &str {
    video
        .and_then(|video| video.codec.as_deref())
        .and_then(|codec| codec.split_whitespace().next())
        .unwrap_or(UNKNOWN)
}

/// `AV1 · 1920×1080 · 60 fps`, the badge after the decoder kind.
fn badge_details(video: Option<&VideoStats>) -> String {
    let codec = short_codec(video);
    let resolution = known(video.and_then(|video| video.resolution).map(resolution));
    let fps = known(
        video
            .and_then(|video| video.decoded_fps)
            .map(|fps| format!("{fps:.0}")),
    );
    format!("{codec} · {resolution} · {fps} fps")
}

fn known(value: Option<String>) -> String {
    value.unwrap_or_else(|| UNKNOWN.to_owned())
}

fn resolution((width, height): (u32, u32)) -> String {
    format!("{width}×{height}")
}

fn bitrate(bits_per_second: f64) -> String {
    if bits_per_second >= 1e6 {
        format!("{:.2} Mbps", bits_per_second / 1e6)
    } else {
        format!("{:.0} kbps", bits_per_second / 1e3)
    }
}

fn ms(value: f64) -> String {
    format!("{value:.1} ms")
}

fn yes_no(value: bool) -> String {
    if value { "yes" } else { "no" }.to_owned()
}

fn lost(packets: i64, percent: Option<f64>) -> String {
    match percent {
        Some(percent) => format!("{packets} ({percent:.2}%)"),
        None => packets.to_string(),
    }
}

fn fps_short(value: Option<f64>) -> String {
    known(value.map(|fps| format!("{fps:.0}")))
}

fn age_short(age_ms: Option<u64>) -> String {
    age_ms.map_or_else(|| UNKNOWN.to_owned(), |n| format!("{n}ms"))
}

pub struct Group {
    title: &'static str,
    rows: Vec<(&'static str, String)>,
}

/// Compact detail rows shown below the live graphs and pipeline strip.
fn detail_groups(stats: Option<&StreamStats>, streamer: &str) -> Vec<Group> {
    let video = stats.and_then(|stats| stats.video.as_ref());
    let v = |field: fn(&VideoStats) -> Option<String>| known(video.and_then(field));
    let mut groups = vec![Group {
        title: "Decoder & Pipeline",
        rows: vec![
            ("Decoder", v(|v| v.decoder.clone())),
            (
                "DMA-BUF imports",
                v(|v| v.imports_per_sec.map(|n| format!("{n:.1} fps"))),
            ),
            (
                "GPU uploads",
                v(|v| {
                    v.upload_bytes_per_sec
                        .map(|n| format!("{:.1} MiB/s", n / 1048576.0))
                }),
            ),
            ("Jitter buffer", v(|v| v.jitter_buffer_ms.map(ms))),
            (
                "NACK / PLI / FIR",
                v(|v| Some(format!("{} / {} / {}", v.nacks, v.plis, v.firs))),
            ),
            ("Key frames", v(|v| Some(v.key_frames.to_string()))),
        ],
    }];
    if let Some(audio) = stats.and_then(|stats| stats.audio.as_ref()) {
        groups.push(Group {
            title: "Audio",
            rows: vec![
                ("Codec", known(audio.codec.clone())),
                ("Bitrate", known(audio.bitrate.map(bitrate))),
                ("Jitter", ms(audio.jitter_ms)),
                ("Packets lost", lost(audio.packets_lost, audio.loss_percent)),
                (
                    "Concealed",
                    known(audio.concealed_percent.map(|p| format!("{p:.2}%"))),
                ),
            ],
        });
    }
    let connection = stats.and_then(|stats| stats.connection.as_ref());
    groups.push(Group {
        title: "Connection & Stream",
        rows: vec![
            (
                "Available bandwidth",
                known(
                    connection
                        .and_then(|c| c.available_incoming_bitrate)
                        .map(bitrate),
                ),
            ),
            (
                "Local candidate",
                known(connection.and_then(|c| c.local_candidate.clone())),
            ),
            (
                "Remote candidate",
                known(connection.and_then(|c| c.remote_candidate.clone())),
            ),
            ("Relayed", known(connection.map(|c| yes_no(c.relayed)))),
            ("Streamer", streamer.to_owned()),
            (
                "Track",
                known(stats.map(|stats| stats.track_sid.to_string())),
            ),
        ],
    });
    groups
}

/// `GPU · AV1 · 1920×1080 · 60 fps`, green on the GPU and amber on the CPU.
/// Clicking toggles the full "Stats for nerds" telemetry HUD.
pub fn badge(
    video: Option<&VideoStats>,
    active: bool,
    on_toggle: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> impl IntoElement {
    let t = Tokens::get(cx);
    let mono = cx.theme().mono_font_family.clone();
    let hardware = video.and_then(|video| video.hardware);
    let (icon, color) = match hardware {
        Some(true) => (IconName::Gpu, t.online),
        Some(false) => (IconName::Cpu, t.idle),
        None => (IconName::Cpu, t.ink_muted),
    };
    let hover_bg = t.raised;
    raised(cx)
        .id("stream-decoder-badge")
        .flex()
        .items_center()
        .gap(px(5.))
        .px(px(8.))
        .py(px(4.))
        .rounded(t.control_radius())
        .bg(t.raised.opacity(if active { 0.96 } else { 0.86 }))
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .tip(if active {
            "Hide stats for nerds"
        } else {
            "Show stats for nerds"
        })
        .on_click(on_toggle)
        .text_size(px(11.5))
        .font_family(mono)
        .child(Icon::new(icon).xsmall().text_color(color))
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(color)
                .child(decoder_kind(hardware)),
        )
        .child(
            div()
                .text_color(t.ink_muted)
                .child(format!("· {}", badge_details(video))),
        )
}

pub fn panel(
    stats: Option<&StreamStats>,
    history: &StatsHistory,
    streamer: &str,
    scroll: &ScrollHandle,
    on_close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> impl IntoElement {
    let t = Tokens::get(cx);
    let (ink, muted, faint, hairline, well, online, idle, danger, accent_text) = (
        t.ink,
        t.ink_muted,
        t.ink_faint,
        t.hairline,
        t.well,
        t.online,
        t.idle,
        t.danger,
        t.accent_text,
    );
    let mono = cx.theme().mono_font_family.clone();
    let video = stats.and_then(|s| s.video.as_ref());
    let audio = stats.and_then(|s| s.audio.as_ref());
    let connection = stats.and_then(|s| s.connection.as_ref());

    // Header pills: hardware decode + zero-copy output + codec.
    let hw_pill = video.and_then(|v| v.hardware).map(|hw| {
        let (label, color) = if hw { ("GPU", online) } else { ("CPU", idle) };
        status_pill(label, color, cx)
    });
    let mem_pill = video.and_then(|v| v.dmabuf).map(|dmabuf| {
        let (label, color) = if dmabuf {
            ("DMA-BUF", online)
        } else {
            ("SYS MEM", idle)
        };
        status_pill(label, color, cx)
    });
    let codec_pill = video.and_then(|v| v.codec.as_deref()).map(|_| {
        div()
            .px(px(6.))
            .py(px(2.))
            .rounded(t.radius(5.))
            .bg(well)
            .shadow(vec![t.edge()])
            .text_size(px(10.))
            .font_family(mono.clone())
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(ink)
            .child(short_codec(video).to_owned())
    });

    // 1. FPS metric card
    let shown_fps = video.and_then(|v| v.shown_fps.or(v.decoded_fps));
    let recv_fps = video.and_then(|v| v.received_fps);
    let fps_value = shown_fps.map_or_else(|| UNKNOWN.to_owned(), |f| format!("{f:.0} fps"));
    let fps_color = match (shown_fps, recv_fps) {
        (Some(s), Some(r)) if r > 5. && s < r * 0.75 => danger,
        (Some(s), _) if s < 20. => idle,
        (Some(_), _) => online,
        (None, _) => muted,
    };
    let fps_sub = known(video.and_then(|v| v.resolution).map(resolution));
    let fps_max = history
        .fps
        .iter()
        .copied()
        .fold(60.0_f64, f64::max)
        .max(1.0);
    let fps_card = metric_card(
        "Frame rate",
        fps_value,
        fps_color,
        fps_sub,
        &history.fps,
        fps_max,
        move |v| {
            if v < 18. {
                danger
            } else if v < 28. {
                idle
            } else {
                online
            }
        },
        mono.clone(),
        cx,
    );

    // 2. Bitrate metric card
    let bitrate_value = video
        .and_then(|v| v.bitrate)
        .map_or_else(|| UNKNOWN.to_owned(), bitrate);
    let audio_sub = audio.and_then(|a| a.bitrate).map_or_else(
        || "no audio".to_owned(),
        |b| format!("audio {}", bitrate(b)),
    );
    let br_max = history
        .bitrate_mbps
        .iter()
        .copied()
        .fold(2.0_f64, f64::max)
        .max(0.5);
    let bitrate_card = metric_card(
        "Bitrate",
        bitrate_value,
        accent_text,
        audio_sub,
        &history.bitrate_mbps,
        br_max,
        move |_| accent_text,
        mono.clone(),
        cx,
    );

    // 3. Decode latency card
    let decode_val = video.and_then(|v| v.decode_ms);
    let decode_str = decode_val.map_or_else(|| UNKNOWN.to_owned(), ms);
    let decode_color = match decode_val {
        Some(v) if v >= 16. => danger,
        Some(v) if v >= 8. => idle,
        Some(_) => online,
        None => muted,
    };
    let convert_sub = video
        .and_then(|v| v.convert_ms)
        .map_or_else(|| "conv —".to_owned(), |c| format!("conv {}", ms(c)));
    let dec_max = history
        .decode_ms
        .iter()
        .copied()
        .fold(16.0_f64, f64::max)
        .max(4.0);
    let decode_card = metric_card(
        "Decode time",
        decode_str,
        decode_color,
        convert_sub,
        &history.decode_ms,
        dec_max,
        move |v| {
            if v >= 16. {
                danger
            } else if v >= 8. {
                idle
            } else {
                online
            }
        },
        mono.clone(),
        cx,
    );

    // 4. Network jitter card
    let jitter_val = video.map(|v| v.jitter_ms);
    let jitter_str = jitter_val.map_or_else(|| UNKNOWN.to_owned(), ms);
    let jitter_color = match jitter_val {
        Some(j) if j >= 35. => danger,
        Some(j) if j >= 15. => idle,
        Some(_) => online,
        None => muted,
    };
    let rtt_sub = match connection.and_then(|c| c.rtt_ms) {
        Some(rtt) => format!("RTT {rtt:.0} ms"),
        None => "RTT —".to_owned(),
    };
    let jit_max = history
        .jitter_ms
        .iter()
        .copied()
        .fold(25.0_f64, f64::max)
        .max(5.0);
    let jitter_card = metric_card(
        "Jitter",
        jitter_str,
        jitter_color,
        rtt_sub,
        &history.jitter_ms,
        jit_max,
        move |v| {
            if v >= 35. {
                danger
            } else if v >= 15. {
                idle
            } else {
                online
            }
        },
        mono.clone(),
        cx,
    );

    // 4-stage live pipeline strip
    let ages = video.map(|v| v.ages).unwrap_or([None; 4]);
    let pipeline = div()
        .p(px(10.))
        .rounded(t.control_radius())
        .bg(well)
        .shadow(vec![t.edge()])
        .child(
            v_flex()
                .gap(px(6.))
                .child(
                    div()
                        .text_size(px(10.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(faint)
                        .child("Frame pipeline"),
                )
                .child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .gap(px(4.))
                        .child(pipeline_stage(
                            "Recv",
                            format!("{} fps", fps_short(video.and_then(|v| v.received_fps))),
                            age_short(ages[0]),
                            mono.clone(),
                            cx,
                        ))
                        .child(div().text_size(px(11.)).text_color(faint).child("→"))
                        .child(pipeline_stage(
                            "Submit",
                            "queue".to_owned(),
                            age_short(ages[1]),
                            mono.clone(),
                            cx,
                        ))
                        .child(div().text_size(px(11.)).text_color(faint).child("→"))
                        .child(pipeline_stage(
                            "Decode",
                            format!("{} fps", fps_short(video.and_then(|v| v.decoded_fps))),
                            age_short(ages[2]),
                            mono.clone(),
                            cx,
                        ))
                        .child(div().text_size(px(11.)).text_color(faint).child("→"))
                        .child(pipeline_stage(
                            "Shown",
                            format!("{} fps", fps_short(video.and_then(|v| v.shown_fps))),
                            age_short(ages[3]),
                            mono.clone(),
                            cx,
                        )),
                ),
        );

    // Health counters strip
    let dropped = video.map(|v| v.frames_dropped);
    let freezes = video.map(|v| (v.freezes, v.freeze_duration));
    let loss = video.map(|v| (v.packets_lost, v.loss_percent));
    let health_row = h_flex()
        .gap(px(6.))
        .child(counter_chip(
            "Dropped",
            dropped.map_or_else(|| UNKNOWN.to_owned(), |n| n.to_string()),
            if dropped.is_some_and(|n| n > 0) {
                idle
            } else {
                ink
            },
            mono.clone(),
            cx,
        ))
        .child(counter_chip(
            "Freezes",
            freezes.map_or_else(|| UNKNOWN.to_owned(), |(n, s)| format!("{n} ({s:.1}s)")),
            if freezes.is_some_and(|(n, _)| n > 0) {
                danger
            } else {
                ink
            },
            mono.clone(),
            cx,
        ))
        .child(counter_chip(
            "Packet loss",
            loss.map_or_else(|| UNKNOWN.to_owned(), |(p, pct)| lost(p, pct)),
            if loss.is_some_and(|(p, _)| p > 0) {
                idle
            } else {
                ink
            },
            mono.clone(),
            cx,
        ));

    let body = v_flex()
        .id("stats-for-nerds-body")
        .min_h_0()
        .overflow_y_scroll()
        .track_scroll(scroll)
        .p(px(14.))
        .gap(px(10.))
        .child(
            h_flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .child(
                    h_flex()
                        .items_center()
                        .gap(px(6.))
                        .min_w_0()
                        .child(
                            div()
                                .text_size(px(13.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(ink)
                                .child("Stats for nerds"),
                        )
                        .when(!streamer.is_empty(), |row| {
                            row.child(
                                div()
                                    .truncate()
                                    .text_size(px(11.5))
                                    .text_color(faint)
                                    .child(format!("· {streamer}")),
                            )
                        }),
                )
                .child(
                    h_flex()
                        .flex_none()
                        .items_center()
                        .gap(px(4.))
                        .children(hw_pill)
                        .children(mem_pill)
                        .children(codec_pill)
                        .child({
                            let hover = t.hover;
                            plain_button("stats-close", IconName::Close, cx)
                                .ml(px(2.))
                                .size(px(22.))
                                .rounded(t.radius(6.))
                                .hover(move |s| s.bg(hover).text_color(ink))
                                .tip("Close")
                                .on_click(on_close)
                        }),
                ),
        )
        .child(
            v_flex()
                .gap(px(6.))
                .child(h_flex().gap(px(6.)).child(fps_card).child(bitrate_card))
                .child(h_flex().gap(px(6.)).child(decode_card).child(jitter_card)),
        )
        .child(pipeline)
        .child(health_row)
        .children(
            detail_groups(stats, streamer)
                .into_iter()
                .map(move |group| {
                    v_flex()
                        .gap(px(3.))
                        .pt(px(8.))
                        .border_t_1()
                        .border_color(hairline)
                        .child(
                            div()
                                .pb(px(2.))
                                .text_size(px(10.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(faint)
                                .child(group.title),
                        )
                        .children(group.rows.into_iter().map(|(label, value)| {
                            h_flex()
                                .justify_between()
                                .gap(px(12.))
                                .text_size(px(11.5))
                                .child(div().flex_none().text_color(muted).child(label))
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_color(ink)
                                        .font_family(mono.clone())
                                        .child(value),
                                )
                        }))
                }),
        );

    raised(cx)
        .id("stats-for-nerds")
        .flex()
        .flex_col()
        .w(px(396.))
        .max_h_full()
        .overflow_hidden()
        .bg(t.raised.opacity(0.92))
        .text_color(ink)
        .child(SmoothScroll::new("stats-for-nerds-smooth", scroll, body))
}

fn status_pill(label: &'static str, color: Hsla, cx: &App) -> Div {
    let t = Tokens::get(cx);
    div()
        .px(px(6.))
        .py(px(2.))
        .rounded(t.radius(5.))
        .bg(color.opacity(0.16))
        .text_size(px(10.))
        .font_weight(FontWeight::BOLD)
        .text_color(color)
        .child(label)
}

#[allow(clippy::too_many_arguments)]
fn metric_card(
    title: &'static str,
    value: String,
    value_color: Hsla,
    subtitle: String,
    samples: &VecDeque<f64>,
    scale_max: f64,
    bar_color: impl Fn(f64) -> Hsla,
    mono: SharedString,
    cx: &App,
) -> Div {
    let t = Tokens::get(cx);
    let pad = HISTORY_LEN.saturating_sub(samples.len());
    let bar_r = t.radius(2.);
    let empty_bar = t.ink.opacity(0.08);

    let sparkline = h_flex()
        .w_full()
        .h(px(SPARK_HEIGHT))
        .items_end()
        .gap(px(1.5))
        .children((0..pad).map(move |_| div().flex_1().h(px(2.)).rounded(bar_r).bg(empty_bar)))
        .children(samples.iter().map(|&sample| {
            let ratio = (sample / scale_max).clamp(0.0, 1.0) as f32;
            let height = (ratio * SPARK_HEIGHT).max(2.5);
            div()
                .flex_1()
                .h(px(height))
                .rounded(bar_r)
                .bg(bar_color(sample).opacity(0.85))
        }));

    v_flex()
        .flex_1()
        .min_w_0()
        .p(px(10.))
        .gap(px(6.))
        .rounded(t.control_radius())
        .bg(t.well)
        .shadow(vec![t.edge()])
        .child(
            h_flex()
                .items_baseline()
                .justify_between()
                .gap(px(6.))
                .child(
                    div()
                        .text_size(px(10.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.ink_faint)
                        .child(title),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(px(10.5))
                        .font_family(mono.clone())
                        .text_color(t.ink_muted)
                        .child(subtitle),
                ),
        )
        .child(
            div()
                .truncate()
                .text_size(px(16.))
                .line_height(px(20.))
                .font_family(mono)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(value_color)
                .child(value),
        )
        .child(sparkline)
}

fn pipeline_stage(
    label: &'static str,
    rate: String,
    age: String,
    mono: SharedString,
    cx: &App,
) -> Div {
    let t = Tokens::get(cx);
    v_flex()
        .flex_1()
        .min_w_0()
        .items_center()
        .gap(px(1.))
        .child(
            div()
                .text_size(px(10.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(t.ink_faint)
                .child(label),
        )
        .child(
            div()
                .text_size(px(11.5))
                .font_family(mono.clone())
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.ink)
                .child(rate),
        )
        .child(
            div()
                .text_size(px(10.))
                .font_family(mono)
                .text_color(t.ink_muted)
                .child(age),
        )
}

fn counter_chip(
    label: &'static str,
    value: String,
    value_color: Hsla,
    mono: SharedString,
    cx: &App,
) -> Div {
    let t = Tokens::get(cx);
    v_flex()
        .flex_1()
        .min_w_0()
        .px(px(9.))
        .py(px(7.))
        .gap(px(2.))
        .rounded(t.control_radius())
        .bg(t.well)
        .shadow(vec![t.edge()])
        .child(
            div()
                .text_size(px(10.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(t.ink_faint)
                .child(label),
        )
        .child(
            div()
                .truncate()
                .text_size(px(12.))
                .font_family(mono)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(value_color)
                .child(value),
        )
}

#[cfg(test)]
mod tests {
    use crate::voice::types::TrackSid;

    use super::{Group, HISTORY_LEN, StatsHistory, badge_details, decoder_kind, detail_groups};
    use crate::voice::stats::{AudioStats, StreamStats, VideoStats};

    fn video() -> VideoStats {
        VideoStats {
            codec: Some("H264 High".into()),
            decoder: Some("VA-API (FFmpeg)".into()),
            hardware: Some(true),
            resolution: Some((1920, 1080)),
            decoded_fps: Some(59.7),
            shown_fps: Some(58.0),
            bitrate: Some(4_250_000.0),
            decode_ms: Some(3.5),
            jitter_ms: 8.2,
            packets_lost: 3,
            loss_percent: Some(0.25),
            ..VideoStats::default()
        }
    }

    #[test]
    fn the_badge_names_the_decoder_codec_size_and_rate() {
        let video = video();
        assert_eq!(decoder_kind(video.hardware), "GPU");
        assert_eq!(badge_details(Some(&video)), "H264 · 1920×1080 · 60 fps");
    }

    #[test]
    fn a_software_decoder_reads_cpu() {
        assert_eq!(decoder_kind(Some(false)), "CPU");
    }

    #[test]
    fn the_badge_shows_dashes_before_stats_arrive() {
        assert_eq!(decoder_kind(None), "—");
        assert_eq!(badge_details(None), "— · — · — fps");
    }

    fn row<'a>(groups: &'a [Group], title: &str, label: &str) -> &'a str {
        let group = groups.iter().find(|group| group.title == title).unwrap();
        &group
            .rows
            .iter()
            .find(|(name, _)| *name == label)
            .unwrap()
            .1
    }

    #[test]
    fn detail_rows_format_known_values() {
        let stats = StreamStats {
            track_sid: TrackSid::from("TR_video"),
            video: Some(video()),
            audio: Some(AudioStats {
                codec: Some("opus".into()),
                bitrate: Some(96_000.0),
                ..AudioStats::default()
            }),
            connection: None,
        };
        let groups = detail_groups(Some(&stats), "ame");
        assert_eq!(
            row(&groups, "Decoder & Pipeline", "Decoder"),
            "VA-API (FFmpeg)"
        );
        assert_eq!(row(&groups, "Audio", "Bitrate"), "96 kbps");
        assert_eq!(row(&groups, "Connection & Stream", "Streamer"), "ame");
        assert_eq!(row(&groups, "Connection & Stream", "Track"), "TR_video");
    }

    #[test]
    fn detail_groups_omit_audio_without_audio_stats() {
        let groups = detail_groups(None, "ame");
        assert!(groups.iter().all(|group| group.title != "Audio"));
        assert_eq!(row(&groups, "Decoder & Pipeline", "Decoder"), "—");
    }

    #[test]
    fn history_caps_samples_and_resets_when_track_changes() {
        let mut history = StatsHistory::default();
        let stats_a = StreamStats {
            track_sid: TrackSid::from("TR_a"),
            video: Some(video()),
            audio: None,
            connection: None,
        };
        for _ in 0..(HISTORY_LEN + 10) {
            history.record(Some(&stats_a));
        }
        assert_eq!(history.fps.len(), HISTORY_LEN);
        assert_eq!(history.bitrate_mbps.len(), HISTORY_LEN);
        assert_eq!(history.decode_ms.len(), HISTORY_LEN);
        assert_eq!(history.jitter_ms.len(), HISTORY_LEN);

        let stats_b = StreamStats {
            track_sid: TrackSid::from("TR_b"),
            video: Some(video()),
            audio: None,
            connection: None,
        };
        history.record(Some(&stats_b));
        assert_eq!(history.fps.len(), 1);

        history.record(None);
        assert!(history.fps.is_empty());
    }
}
