mod cards;
mod details;
mod format;
mod frame_pipeline;
mod history;

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use self::format::{UNKNOWN, known, resolution};
pub use self::history::StatsHistory;
use lemon_components::badge::Badge;
use lemon_components::button::IconButton;
use lemon_components::control::{Tone, focusable, pressable};
use lemon_components::smooth_scroll::SmoothScroll;
use lemon_theme::surface::{Tip as _, raised};
use lemon_theme::tokens::{Radius, TextSize, Tokens};
use lemon_voice::{StreamStats, VideoStats};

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
    let badge = raised(cx)
        .id("stream-decoder-badge")
        .role(Role::Button)
        .aria_label("Stats for nerds")
        .flex()
        .items_center()
        .gap(px(5.))
        .px(px(8.))
        .py(px(4.))
        .rounded(t.radius(Radius::Control))
        .bg(t.raised.opacity(if active { 0.96 } else { 0.86 }))
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .tip(if active {
            "Hide stats for nerds"
        } else {
            "Show stats for nerds"
        })
        .text_size(TextSize::Caption)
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
        );
    pressable(
        focusable(badge, t.float_shadow(), t.accent_text),
        Some(Box::new(on_toggle)),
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
    let video = stats.and_then(|stats| stats.video.as_ref());
    let row = || h_flex().gap(px(6.));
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
                .child(heading(streamer, cx))
                .child(
                    h_flex()
                        .flex_none()
                        .items_center()
                        .gap(px(4.))
                        .children(video.map(path_badges).into_iter().flatten())
                        .child(
                            IconButton::new("stats-close", IconName::Close, "Close")
                                .small()
                                .on_click(on_close),
                        ),
                ),
        )
        .child(
            v_flex()
                .gap(px(6.))
                .child(
                    row()
                        .child(cards::frame_rate(video, history, cx))
                        .child(cards::bit_rate(stats, history, cx)),
                )
                .child(
                    row()
                        .child(cards::decode_latency(video, history, cx))
                        .child(cards::jitter(stats, history, cx)),
                ),
        )
        .child(frame_pipeline::card(video, history, cx))
        .child(cards::losses(video, cx))
        .children(details::details(stats, streamer, cx));

    raised(cx)
        .id("stats-for-nerds")
        .flex()
        .flex_col()
        .w(px(396.))
        .max_h_full()
        .overflow_hidden()
        .bg(t.raised.opacity(0.92))
        .text_color(t.ink)
        .child(SmoothScroll::new("stats-for-nerds-smooth", scroll, body))
}

fn heading(streamer: &str, cx: &App) -> Div {
    let t = Tokens::get(cx);
    h_flex()
        .items_center()
        .gap(px(6.))
        .min_w_0()
        .child(
            div()
                .text_size(TextSize::Body)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.ink)
                .child("Stats for nerds"),
        )
        .when(!streamer.is_empty(), |row| {
            row.child(
                div()
                    .truncate()
                    .text_size(TextSize::Caption)
                    .text_color(t.ink_faint)
                    .child(format!("· {streamer}")),
            )
        })
}

fn path_badges(video: &VideoStats) -> impl Iterator<Item = Badge> {
    let either = |good: Option<bool>, yes, no| {
        good.map(|good| match good {
            true => Badge::new(yes).tone(Tone::Online),
            false => Badge::new(no).tone(Tone::Idle),
        })
    };
    [
        either(video.hardware, "GPU", "CPU"),
        either(video.dmabuf, "DMA-BUF", "SYS MEM"),
        video
            .codec
            .as_ref()
            .map(|_| Badge::key(short_codec(Some(video)).to_owned())),
    ]
    .into_iter()
    .flatten()
}

fn mono(cx: &App) -> SharedString {
    cx.theme().mono_font_family.clone()
}
