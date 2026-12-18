//! The "Frame pipeline" card: received → decoded → shown, one sparkline per stage.

use std::collections::VecDeque;

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

use super::{
    StatsHistory, UNKNOWN, card as well, card_header, fps_bar_color, fps_scale, sparkline,
};
use crate::design::tokens::Tokens;
use crate::voice::stats::VideoStats;

/// Seconds of history each stage sparkline shows.
const STAGE_SLOTS: usize = 14;
/// A stage running below this share of the received rate is falling behind.
const LAG_RATIO: f64 = 0.82;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum StageHealth {
    Idle,
    Flowing,
    Lagging,
    Stalled,
}

impl StageHealth {
    /// Health from how long ago the stage last handled a frame.
    fn from_age(age_ms: Option<u64>) -> Self {
        match age_ms {
            None => Self::Idle,
            Some(ms) if ms >= 400 => Self::Stalled,
            Some(ms) if ms >= 100 => Self::Lagging,
            Some(_) => Self::Flowing,
        }
    }

    /// Downgrades a flowing stage whose rate trails the received rate.
    fn trailing(self, fps: Option<f64>, received: Option<f64>) -> Self {
        match (fps, received) {
            (Some(fps), Some(rx)) if self == Self::Flowing && rx > 5. && fps < rx * LAG_RATIO => {
                Self::Lagging
            }
            _ => self,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Idle => "IDLE",
            Self::Flowing => "FLOWING",
            Self::Lagging => "LAGGING",
            Self::Stalled => "STALLED",
        }
    }

    fn color(self, t: &Tokens) -> Hsla {
        match self {
            Self::Idle => t.ink_faint,
            Self::Flowing => t.online,
            Self::Lagging => t.idle,
            Self::Stalled => t.danger,
        }
    }
}

struct Stage<'a> {
    label: &'static str,
    samples: &'a VecDeque<f64>,
    age_ms: Option<u64>,
    health: StageHealth,
}

pub(super) fn card(
    video: Option<&VideoStats>,
    history: &StatsHistory,
    mono: SharedString,
    cx: &App,
) -> Div {
    let t = Tokens::get(cx);
    let ages = video.map_or([None; 4], |v| v.ages);
    let received = video.and_then(|v| v.received_fps);
    let decoded = video.and_then(|v| v.decoded_fps);
    let shown = video.and_then(|v| v.shown_fps.or(v.decoded_fps));

    let stages = [
        Stage {
            label: "Received",
            samples: &history.received_fps,
            age_ms: ages[0],
            health: StageHealth::from_age(ages[0]),
        },
        Stage {
            label: "Decoded",
            samples: &history.decoded_fps,
            age_ms: ages[2],
            health: StageHealth::from_age(ages[2]).trailing(decoded, received),
        },
        Stage {
            label: "Shown",
            samples: &history.fps,
            age_ms: ages[3],
            health: StageHealth::from_age(ages[3]).trailing(shown, received),
        },
    ];
    let status = stages
        .iter()
        .map(|s| s.health)
        .max()
        .unwrap_or(StageHealth::Idle);
    let shown_health = stages[2].health;

    let path = video.and_then(|v| match (v.dmabuf, v.hardware) {
        (Some(true), _) => Some("DMA-BUF"),
        (_, Some(true)) => Some("GPU"),
        (Some(false), _) | (_, Some(false)) => Some("SYS MEM"),
        _ => None,
    });
    let latency = video
        .and_then(|v| v.decode_ms)
        .map(|decode| decode + video.and_then(|v| v.convert_ms).unwrap_or(0.));
    let subtitle = match (path, latency) {
        _ if status == StageHealth::Stalled => "stalled".to_owned(),
        (Some(path), Some(ms)) => format!("{path} · {ms:.1} ms"),
        (Some(path), None) => path.to_owned(),
        (None, Some(ms)) => format!("{ms:.1} ms"),
        (None, None) => UNKNOWN.to_owned(),
    };

    let scale = fps_scale(stages.iter().flat_map(|s| s.samples.iter()));
    let value = h_flex()
        .items_baseline()
        .gap(px(5.))
        .min_w_0()
        .text_size(px(16.))
        .line_height(px(20.))
        .font_family(mono.clone())
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(shown_health.color(t))
        .child(fps_text(received))
        .child(
            div()
                .font_weight(FontWeight::NORMAL)
                .text_color(t.ink_faint)
                .child("→"),
        )
        .child(fps_text(shown))
        .child(
            div()
                .text_size(px(11.))
                .font_weight(FontWeight::NORMAL)
                .text_color(t.ink_muted)
                .child("fps"),
        );

    well(cx)
        .child(card_header("Frame pipeline", subtitle, mono.clone(), cx))
        .child(
            h_flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .child(value)
                .child(status_pill(status, mono.clone(), t)),
        )
        .child(h_flex().gap(px(8.)).children(stages.iter().map(|stage| {
            let age_color = match stage.health {
                StageHealth::Flowing | StageHealth::Idle => t.ink_faint,
                health => health.color(t),
            };
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(4.))
                .child(sparkline(
                    stage.samples,
                    STAGE_SLOTS,
                    scale,
                    move |v| fps_bar_color(t, v),
                    cx,
                ))
                .child(
                    h_flex()
                        .justify_between()
                        .gap(px(4.))
                        .text_size(px(9.5))
                        .child(div().text_color(t.ink_faint).child(stage.label))
                        .child(
                            div().font_family(mono.clone()).text_color(age_color).child(
                                stage
                                    .age_ms
                                    .map_or_else(|| UNKNOWN.to_owned(), |ms| format!("{ms}ms")),
                            ),
                        ),
                )
        })))
}

fn fps_text(fps: Option<f64>) -> String {
    fps.map_or_else(|| UNKNOWN.to_owned(), |f| format!("{f:.0}"))
}

fn status_pill(status: StageHealth, mono: SharedString, t: &Tokens) -> Div {
    let color = status.color(t);
    h_flex()
        .flex_none()
        .items_center()
        .gap(px(5.))
        .px(px(6.))
        .py(px(1.5))
        .rounded_full()
        .bg(color.opacity(0.14))
        .child(div().size(px(5.)).rounded_full().bg(color))
        .child(
            div()
                .text_size(px(9.5))
                .font_family(mono)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(color)
                .child(status.label()),
        )
}

#[cfg(test)]
mod tests {
    use super::StageHealth;

    #[test]
    fn stage_health_reads_age_and_trailing_rate() {
        assert!(StageHealth::from_age(None) == StageHealth::Idle);
        assert!(StageHealth::from_age(Some(16)) == StageHealth::Flowing);
        assert!(StageHealth::from_age(Some(150)) == StageHealth::Lagging);
        assert!(StageHealth::from_age(Some(500)) == StageHealth::Stalled);

        let flowing = StageHealth::Flowing;
        assert!(flowing.trailing(Some(40.), Some(60.)) == StageHealth::Lagging);
        assert!(flowing.trailing(Some(58.), Some(60.)) == StageHealth::Flowing);
        assert!(StageHealth::Stalled.trailing(Some(40.), Some(60.)) == StageHealth::Stalled);
    }
}
