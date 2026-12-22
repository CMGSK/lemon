use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

use super::format::{bitrate, known, lost, ms, yes_no};
use lemon_components::stat::mono;
use lemon_theme::tokens::{TextSize, Tokens};
use lemon_voice::{StreamStats, VideoStats};

struct Group {
    title: &'static str,
    rows: Vec<(&'static str, String)>,
}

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

pub(super) fn details(stats: Option<&StreamStats>, streamer: &str, cx: &App) -> Vec<Div> {
    detail_groups(stats, streamer)
        .into_iter()
        .map(|group| group.render(cx))
        .collect()
}

impl Group {
    fn render(self, cx: &App) -> Div {
        let t = Tokens::get(cx);
        v_flex()
            .gap(px(3.))
            .pt(px(8.))
            .border_t_1()
            .border_color(t.hairline)
            .child(
                div()
                    .pb(px(2.))
                    .text_size(TextSize::Micro)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.ink_faint)
                    .child(self.title),
            )
            .children(self.rows.into_iter().map(|(label, value)| {
                h_flex()
                    .justify_between()
                    .gap(px(12.))
                    .text_size(TextSize::Caption)
                    .child(div().flex_none().text_color(t.ink_muted).child(label))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(t.ink)
                            .font_family(mono(cx))
                            .child(value),
                    )
            }))
    }
}
