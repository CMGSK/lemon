//! The decoder badge and the stats for nerds panel drawn over a watched
//! screen share.

use std::time::Instant;

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::*;

use crate::voice::stats::{StreamStats, VideoStats};

const UNKNOWN: &str = "—";

/// Counts the frames the view actually shows, which can be fewer than the
/// decoder hands over when the UI falls behind.
#[derive(Default)]
pub struct ShownRate {
    frames: u64,
    mark: Option<(Instant, u64)>,
    fps: Option<f64>,
}

impl ShownRate {
    pub fn count(&mut self) {
        self.frames += 1;
    }

    /// Updates the rate from the frames shown since the last sample.
    pub fn sample(&mut self, now: Instant) {
        if let Some((at, frames)) = self.mark {
            let elapsed = now.duration_since(at).as_secs_f64();
            if elapsed > 0.0 {
                self.fps = Some((self.frames - frames) as f64 / elapsed);
            }
        }
        self.mark = Some((now, self.frames));
    }

    pub fn fps(&self) -> Option<f64> {
        self.fps
    }
}

fn decoder_kind(hardware: Option<bool>) -> &'static str {
    match hardware {
        Some(true) => "GPU",
        Some(false) => "CPU",
        None => UNKNOWN,
    }
}

/// `AV1 · 1920×1080 · 60 fps`, the badge after the decoder kind.
fn badge_details(video: Option<&VideoStats>) -> String {
    let codec = video
        .and_then(|video| video.codec.as_deref())
        .and_then(|codec| codec.split_whitespace().next())
        .unwrap_or(UNKNOWN);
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

fn fps(value: Option<f64>) -> String {
    known(value.map(|fps| format!("{fps:.0}")))
}

pub struct Group {
    title: &'static str,
    rows: Vec<(&'static str, String)>,
}

/// The panel's contents, with `—` for anything not known yet.
fn groups(
    stats: Option<&StreamStats>,
    shown_fps: Option<f64>,
    streamer: &str,
    track: &str,
) -> Vec<Group> {
    let video = stats.and_then(|stats| stats.video.as_ref());
    let v = |field: fn(&VideoStats) -> Option<String>| known(video.and_then(field));
    let mut groups = vec![Group {
        title: "Video",
        rows: vec![
            ("Codec", v(|v| v.codec.clone())),
            ("Decoder", v(|v| v.decoder.clone())),
            ("Hardware", v(|v| v.hardware.map(yes_no))),
            ("Resolution", v(|v| v.resolution.map(resolution))),
            (
                "FPS recv / dec / out / shown",
                format!(
                    "{} / {} / {} / {}",
                    fps(video.and_then(|v| v.received_fps)),
                    fps(video.and_then(|v| v.decoded_fps)),
                    fps(video.and_then(|v| v.output_fps)),
                    fps(shown_fps),
                ),
            ),
            ("Bitrate", v(|v| v.bitrate.map(bitrate))),
            ("Frames dropped", v(|v| Some(v.frames_dropped.to_string()))),
            (
                "Freezes",
                v(|v| Some(format!("{} ({:.1} s)", v.freezes, v.freeze_duration))),
            ),
            (
                "Decode time",
                v(|v| v.decode_ms.map(|t| format!("{} / frame", ms(t)))),
            ),
            (
                "Convert time",
                v(|v| v.convert_ms.map(|t| format!("{} / frame", ms(t)))),
            ),
            ("Jitter", v(|v| Some(ms(v.jitter_ms)))),
            ("Jitter buffer", v(|v| v.jitter_buffer_ms.map(ms))),
            (
                "Packets lost",
                v(|v| Some(lost(v.packets_lost, v.loss_percent))),
            ),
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
        title: "Connection",
        rows: vec![
            (
                "RTT",
                known(
                    connection
                        .and_then(|c| c.rtt_ms)
                        .map(|rtt| format!("{rtt:.0} ms")),
                ),
            ),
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
        ],
    });
    groups.push(Group {
        title: "Stream",
        rows: vec![
            ("Streamer", streamer.to_owned()),
            ("Track", track.to_owned()),
        ],
    });
    groups
}

/// `GPU · AV1 · 1920×1080 · 60 fps`, green on the GPU and amber on the CPU.
pub fn badge(video: Option<&VideoStats>, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    let hardware = video.and_then(|video| video.hardware);
    let (icon, color) = match hardware {
        Some(true) => (IconName::Gpu, theme.success),
        Some(false) => (IconName::Cpu, theme.warning),
        None => (IconName::Cpu, theme.muted_foreground),
    };
    h_flex()
        .gap_1()
        .px_2()
        .py_0p5()
        .rounded_md()
        .bg(theme.background.opacity(0.8))
        .text_xs()
        .font_family(theme.mono_font_family.clone())
        .child(Icon::new(icon).xsmall().text_color(color))
        .child(
            div()
                .font_semibold()
                .text_color(color)
                .child(decoder_kind(hardware)),
        )
        .child(div().child(format!("· {}", badge_details(video))))
}

pub fn panel(
    stats: Option<&StreamStats>,
    shown_fps: Option<f64>,
    streamer: &str,
    track: &str,
    cx: &App,
) -> impl IntoElement {
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let mono = theme.mono_font_family.clone();
    v_flex()
        .id("stats-for-nerds")
        .w(px(360.))
        .max_h_full()
        .overflow_y_scroll()
        .gap_2()
        .p_3()
        .rounded_lg()
        .border_1()
        .border_color(theme.border)
        .bg(theme.background.opacity(0.85))
        .text_xs()
        .child(div().text_sm().font_semibold().child("Stats for nerds"))
        .children(
            groups(stats, shown_fps, streamer, track)
                .into_iter()
                .map(|group| {
                    v_flex()
                        .gap_0p5()
                        .child(div().font_semibold().text_color(muted).child(group.title))
                        .children(group.rows.into_iter().map(|(label, value)| {
                            h_flex()
                                .justify_between()
                                .gap_4()
                                .child(div().flex_none().text_color(muted).child(label))
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .font_family(mono.clone())
                                        .child(value),
                                )
                        }))
                }),
        )
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use livekit::prelude::TrackSid;

    use super::{Group, ShownRate, badge_details, decoder_kind, groups};
    use crate::voice::stats::{AudioStats, StreamStats, VideoStats};

    fn video() -> VideoStats {
        VideoStats {
            codec: Some("H264 High".into()),
            decoder: Some("VA-API (FFmpeg)".into()),
            hardware: Some(true),
            resolution: Some((1920, 1080)),
            decoded_fps: Some(59.7),
            bitrate: Some(4_250_000.0),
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
    fn panel_rows_format_known_values() {
        let stats = StreamStats {
            track_sid: TrackSid::try_from("TR_video".to_owned()).unwrap(),
            video: Some(video()),
            audio: Some(AudioStats {
                codec: Some("opus".into()),
                bitrate: Some(96_000.0),
                ..AudioStats::default()
            }),
            connection: None,
        };
        let groups = groups(Some(&stats), Some(58.0), "ame", "TR_video");
        assert_eq!(row(&groups, "Video", "Bitrate"), "4.25 Mbps");
        assert_eq!(row(&groups, "Video", "Hardware"), "yes");
        assert_eq!(row(&groups, "Video", "Packets lost"), "3 (0.25%)");
        assert_eq!(
            row(&groups, "Video", "FPS recv / dec / out / shown"),
            "— / 60 / — / 58"
        );
        assert_eq!(row(&groups, "Video", "Decode time"), "—");
        assert_eq!(row(&groups, "Audio", "Bitrate"), "96 kbps");
        assert_eq!(row(&groups, "Connection", "RTT"), "—");
        assert_eq!(row(&groups, "Stream", "Streamer"), "ame");
    }

    #[test]
    fn the_panel_has_no_audio_group_without_audio() {
        let groups = groups(None, None, "ame", "TR_video");
        assert!(groups.iter().all(|group| group.title != "Audio"));
        assert_eq!(row(&groups, "Video", "Codec"), "—");
        assert_eq!(row(&groups, "Video", "Frames dropped"), "—");
    }

    #[test]
    fn the_shown_rate_counts_frames_between_samples() {
        let mut rate = ShownRate::default();
        let start = Instant::now();
        rate.count();
        rate.sample(start);
        assert_eq!(rate.fps(), None);
        for _ in 0..30 {
            rate.count();
        }
        rate.sample(start + Duration::from_millis(500));
        assert_eq!(rate.fps(), Some(60.0));
    }
}
