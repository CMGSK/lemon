//! Headless GPUI + micro-benchmark for `EmojiText` full-frame rendering,
//! layout, paint, and emoji rasterization.
//!
//! Uses `gpui-kit`'s `HeadlessAppContext` with the real platform text system
//! and offscreen WGPU renderer so `window.render_frame(cx)` exercises the full
//! `Render -> prepaint -> layout -> paint` pipeline synchronously.
//!
//! ```sh
//! nix develop -c bench/emoji.sh
//! ```

use std::hint::black_box;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::http_client::{AsyncBody, HttpClient, Response};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AppContext as _, Context, HeadlessAppContext, IntoElement, ParentElement as _, Render,
    RenderOnce as _, SharedString, Styled as _, Window, assets, div, init, platform, px, size,
};
use serde_json::json;

use super::EmojiText;
use super::highlights::{Styles, highlights};
use crate::emoji;
use crate::markup::{Rich, Span, SpanKind};
use lemon_theme::fonts;
use lemon_theme::tokens::{AvatarShape, DarkTheme, Look, Palette, Radius};

/// Realistic multi-path emoji SVG (comparable to Twemoji CDN SVGs) served from
/// an in-memory `HttpClient` so CDN `resvg::render` is benchmarked deterministically
/// without network latency.
const SAMPLE_EMOJI_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 36 36">
  <circle fill="#FFCC4D" cx="18" cy="18" r="18"/>
  <circle fill="#FF7892" cx="29" cy="22" r="5"/>
  <circle fill="#FF7892" cx="7" cy="22" r="5"/>
  <circle fill="#F5F8FA" cx="11.5" cy="16.5" r="5.5"/>
  <circle fill="#F5F8FA" cx="24.5" cy="16.5" r="5.5"/>
  <circle fill="#664500" cx="11.5" cy="16.5" r="2.5"/>
  <circle fill="#664500" cx="24.5" cy="16.5" r="2.5"/>
  <path fill="#664500" d="M23.5 27.5h-11c-.552 0-1-.448-1-1s.448-1 1-1h11c.552 0 1 .448 1 1s-.448 1-1 1z"/>
  <path fill="#664500" d="M29 10.5c-.256 0-.512-.098-.707-.293-1.414-1.414-3.28-2.207-5.293-2.207-.552 0-1-.448-1-1s.448-1 1-1c2.55 0 4.92.993 6.707 2.793.391.391.391 1.023 0 1.414-.195.195-.451.293-.707.293zm-22 0c-.256 0-.512-.098-.707-.293-.391-.391-.391-1.023 0-1.414C7.98 6.993 10.35 6 12.9 6c.552 0 1 .448 1 1s-.448 1-1 1c-2.013 0-3.879.793-5.293 2.207-.195.195-.451.293-.707.293z"/>
</svg>"##;

struct MemoryEmojiCdn;

impl HttpClient for MemoryEmojiCdn {
    fn user_agent(&self) -> Option<&gpui_kit::http_client::http::HeaderValue> {
        None
    }

    fn proxy(&self) -> Option<&gpui_kit::http_client::Url> {
        None
    }

    fn send(
        &self,
        _req: gpui_kit::http_client::http::Request<AsyncBody>,
    ) -> futures::future::BoxFuture<'static, anyhow::Result<Response<AsyncBody>>> {
        Box::pin(async move {
            Ok(Response::builder()
                .status(200)
                .body(AsyncBody::from(SAMPLE_EMOJI_SVG.to_vec()))
                .unwrap())
        })
    }
}

/// Realistic single-frame UI workload:
/// - 80 emoji channel/user names (`Kind::Name`, 48 distinct system color emoji)
/// - 40 plain / CJK / Cyrillic / accented names (`Kind::Name`, non-emoji)
/// - 20 mention + link messages (`Kind::Message`, mention padding `\u{2005}\u{2060}\u{00A0}`)
/// - 15 emoji & jumbo messages (`Kind::Message`, CDN SVG emoji)
/// - 10 overlapping bold + italic + link embeds (`Kind::Prose`)
struct Workload {
    emoji_names: Vec<SharedString>,
    plain_names: Vec<SharedString>,
    mention_messages: Vec<Rich>,
    emoji_messages: Vec<Rich>,
    rich_embeds: Vec<Rich>,
}

impl Workload {
    fn build() -> Self {
        let emoji_pool = [
            "🔥announcements",
            "🎮gaming-lounge",
            "🍜food-pics",
            "🚀releases",
            "🎵music-bot",
            "📸screenshots",
            "💻dev-chat",
            "🎨art-showcase",
            "🏆tournaments",
            "⚡performance",
            "🎉events",
            "🛠️support",
            "📦deployments",
            "🌍international",
            "🤖bot-commands",
            "📚resources",
            "🧠brainstorm",
            "🦊fox-den",
            "🐳containers",
            "🦀rust-lang",
            "🎸jam-room",
            "🍕pizza-night",
            "🌊chill-zone",
            "🏔️hiking",
            "🛰️telemetry",
            "🔒security",
            "🧪experiments",
            "📈metrics",
            "🎬movies",
            "☕coffee-bar",
            "🌈showcase",
            "🎯roadmap",
            "🧩puzzles",
            "🎤voice-lounge",
            "🎲board-games",
            "🌙night-owls",
            "⚙️devops",
            "🔭research",
            "💎highlights",
            "🐉dragons",
            "🍀lucky",
            "🎭memes",
            "📌pinned",
            "🔔alerts",
            "🧭guides",
            "🛠️tooling",
            "💡ideas",
            "🚦status",
        ];
        let emoji_names = (0..80)
            .map(|i| SharedString::from(format!("{}-{i}", emoji_pool[i % emoji_pool.len()])))
            .collect();

        let plain_pool = [
            "general-chat",
            "off-topic",
            "voice-text",
            "café-lounge",
            "日本語チャット",
            "한국어-채팅",
            "общий-чат",
            "résumé-review",
        ];
        let plain_names = (0..40)
            .map(|i| SharedString::from(format!("{}-{i}", plain_pool[i % plain_pool.len()])))
            .collect();

        let mention_messages = (0..20)
            .map(|i| {
                let text = format!(
                    "\u{2005}\u{2060}@Ame\u{00A0}Chan\u{2005} check out https://fluxer.com/docs/{i} — résumé looks great!"
                );
                let mention_end = "\u{2005}\u{2060}@Ame\u{00A0}Chan\u{2005}".len();
                let url_start = text.find("https://").unwrap();
                let url_end = text[url_start..].find(' ').unwrap() + url_start;
                Rich {
                    text: text.into(),
                    spans: Arc::from([
                        Span {
                            range: 0..mention_end,
                            kind: SpanKind::Mention(None),
                        },
                        Span {
                            range: url_start..url_end,
                            kind: SpanKind::Link(format!("https://fluxer.com/docs/{i}").into()),
                        },
                    ]),
                }
            })
            .collect();

        let emoji_messages = (0..15)
            .map(|i| {
                let text = if i % 3 == 0 {
                    "😳 🍜 🚀 🔥 💯".to_owned()
                } else {
                    format!(
                        "\u{2005}\u{2060}@Calvo\u{2005} ship #{i} looks 🚀🔥 let's go 👍🏽🎉 https://example.com/{i}"
                    )
                };
                let mut spans = Vec::new();
                if i % 3 != 0 {
                    let mention_end = "\u{2005}\u{2060}@Calvo\u{2005}".len();
                    spans.push(Span {
                        range: 0..mention_end,
                        kind: SpanKind::Mention(None),
                    });
                    if let Some(url_start) = text.find("https://") {
                        spans.push(Span {
                            range: url_start..text.len(),
                            kind: SpanKind::Link(format!("https://example.com/{i}").into()),
                        });
                    }
                }
                Rich {
                    text: text.into(),
                    spans: spans.into(),
                }
            })
            .collect();

        let rich_embeds = (0..10)
            .map(|i| {
                let text = format!(
                    "Release v0.{i}.0 🚀 — bold link https://fluxer.com/r/{i} with italic notes ✨"
                );
                let url_start = text.find("https://").unwrap();
                let url_end = text[url_start..].find(' ').unwrap() + url_start;
                let text_len = text.len();
                Rich {
                    text: text.into(),
                    spans: Arc::from([
                        Span {
                            range: 0..url_end,
                            kind: SpanKind::Bold,
                        },
                        Span {
                            range: url_start..url_end,
                            kind: SpanKind::Link(format!("https://fluxer.com/r/{i}").into()),
                        },
                        Span {
                            range: url_start..text_len,
                            kind: SpanKind::Italic,
                        },
                    ]),
                }
            })
            .collect();

        Self {
            emoji_names,
            plain_names,
            mention_messages,
            emoji_messages,
            rich_embeds,
        }
    }

    fn total_elements(&self) -> usize {
        self.emoji_names.len()
            + self.plain_names.len()
            + self.mention_messages.len()
            + self.emoji_messages.len()
            + self.rich_embeds.len()
    }
}

struct BenchView {
    workload: Workload,
    /// Forces dirtying when incremented so GPUI re-renders the full view every frame.
    tick: usize,
    measure_render_only: bool,
    last_render_only_us: f64,
}

impl Render for BenchView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.measure_render_only {
            let t0 = Instant::now();
            for name in &self.workload.emoji_names {
                black_box(EmojiText::new(name.clone()).render(window, cx));
            }
            for name in &self.workload.plain_names {
                black_box(EmojiText::new(name.clone()).render(window, cx));
            }
            for (i, rich) in self.workload.mention_messages.iter().enumerate() {
                black_box(EmojiText::message(("m", i), rich.clone()).render(window, cx));
            }
            for (i, rich) in self.workload.emoji_messages.iter().enumerate() {
                black_box(EmojiText::message(("e", i), rich.clone()).render(window, cx));
            }
            for (i, rich) in self.workload.rich_embeds.iter().enumerate() {
                black_box(EmojiText::rich(("r", i), rich.clone()).render(window, cx));
            }
            self.last_render_only_us = t0.elapsed().as_secs_f64() * 1e6;
            return div().size_full();
        }
        div()
            .size_full()
            .flex()
            .flex_row()
            .text_sm()
            .child(
                div()
                    .w(px(260.))
                    .flex()
                    .flex_col()
                    .children(
                        self.workload
                            .emoji_names
                            .iter()
                            .map(|name| div().child(EmojiText::new(name.clone()))),
                    )
                    .children(
                        self.workload
                            .plain_names
                            .iter()
                            .map(|name| div().child(EmojiText::new(name.clone()))),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .children(
                        self.workload
                            .mention_messages
                            .iter()
                            .enumerate()
                            .map(|(i, rich)| {
                                div().child(EmojiText::message(("mention", i), rich.clone()))
                            }),
                    )
                    .children(
                        self.workload
                            .emoji_messages
                            .iter()
                            .enumerate()
                            .map(|(i, rich)| {
                                div().child(EmojiText::message(("emoji", i), rich.clone()))
                            }),
                    )
                    .children(
                        self.workload
                            .rich_embeds
                            .iter()
                            .enumerate()
                            .map(|(i, rich)| {
                                div().child(EmojiText::rich(("embed", i), rich.clone()))
                            }),
                    )
                    .child(format!("tick {}", self.tick)),
            )
    }
}

fn bench_overlapping_highlights() -> f64 {
    let styles = Styles {
        mention: gpui_kit::HighlightStyle::default(),
        link: gpui_kit::HighlightStyle {
            color: Some(gpui_kit::red()),
            ..Default::default()
        },
        code: gpui_kit::HighlightStyle::default(),
        timestamp: gpui_kit::HighlightStyle::default(),
        shown: gpui_kit::HighlightStyle::default(),
        hidden: gpui_kit::black(),
    };
    let mut spans = Vec::with_capacity(120);
    for i in 0..40 {
        let base = i * 20;
        spans.push(Span {
            range: base..base + 18,
            kind: SpanKind::Bold,
        });
        spans.push(Span {
            range: base + 4..base + 14,
            kind: SpanKind::Italic,
        });
        spans.push(Span {
            range: base + 6..base + 12,
            kind: SpanKind::Link("https://fluxer.com".into()),
        });
    }
    let iters = 2_000;
    let start = Instant::now();
    for _ in 0..iters {
        black_box(highlights(black_box(&spans), &styles));
    }
    start.elapsed().as_secs_f64() * 1e6 / iters as f64
}

fn bench_non_emoji_segmentation() -> f64 {
    let inputs = [
        "\u{2005}\u{2060}@Ame\u{00A0}Chan\u{2005} hello from Fluxer!",
        "日本語のチャットメッセージです。よろしくお願いします。",
        "café naïve résumé — “smart quotes” and em-dash…",
        "general-chat-announcements",
    ];
    let iters = 20_000;
    let start = Instant::now();
    for _ in 0..iters {
        for s in &inputs {
            black_box(emoji::message_segments(black_box(s)));
        }
    }
    start.elapsed().as_secs_f64() * 1e6 / (iters * inputs.len()) as f64
}

#[core::prelude::v1::test]
#[ignore = "benchmark: runs headless GPUI full-frame EmojiText benchmark"]
fn emoji_text_render_benchmark() {
    let frames: usize = std::env::var("LEMON_BENCH_FRAMES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(100);

    let highlights_us = bench_overlapping_highlights();
    let segment_non_emoji_us = bench_non_emoji_segmentation();

    let mut cx = HeadlessAppContext::with_platform(
        platform::current_platform(true).text_system(),
        Arc::new(assets::AllAssets),
        platform::current_headless_renderer,
    );
    cx.update(|cx| {
        cx.set_http_client(Arc::new(MemoryEmojiCdn));
        init(cx);
        lemon_theme::install(
            Look {
                palette: Palette::Dark(DarkTheme::default()),
                glass: true,
                corner_radius: Radius::DEFAULT_SCALE,
                avatar_shape: AvatarShape::default(),
            },
            cx,
        );
        emoji::init(cx);
        emoji::set_cdn(Some("https://bench.local"), cx);
        fonts::init(cx);
    });

    // Wait until `emoji::init` has finished locating the system emoji font
    // using a probe emoji ("🍋") that is NOT part of `Workload`, so all 16
    // workload emoji remain completely cold for frame #1 on both branches.
    let probe_deadline = Instant::now() + Duration::from_secs(5);
    let mut emoji_font_ready = false;
    while Instant::now() < probe_deadline {
        cx.run_until_parked();
        if cx.update(|cx| emoji::metrics("🍋", cx).is_some()) {
            emoji_font_ready = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }

    let workload = Workload::build();
    let elements_per_frame = workload.total_elements();
    let mut view_slot = None;
    let handle: gpui_kit::AnyWindowHandle = cx
        .open_window(size(px(1280.), px(900.)), |window, cx| {
            let view = cx.new(|_| BenchView {
                workload,
                tick: 0,
                measure_render_only: false,
                last_render_only_us: 0.0,
            });
            view_slot = Some(view.clone());
            cx.new(|cx| gpui_kit::base::Root::new(view, window, cx))
        })
        .expect("open headless window")
        .into();
    let view = view_slot.expect("bench view created");

    // Cold frame #1: full Render -> prepaint -> layout -> paint -> GPU upload.
    // On master, this synchronously runs Swash shaping, PNG strike decode,
    // 278 KB CatmullRom float resize for all 48 distinct system emoji, plus
    // 6x shape_line per emoji element on the main UI thread.
    let cold_frame_ms = cx
        .update_window(handle, |_, window, cx| {
            let t0 = Instant::now();
            window.render_frame(cx);
            t0.elapsed().as_secs_f64() * 1e3
        })
        .expect("cold frame");

    // Let in-memory CDN SVG fetches arrive, then measure frame #2 (where on
    // master `resvg::render` runs synchronously on the UI thread for every
    // newly arrived SVG!).
    cx.run_until_parked();
    std::thread::sleep(Duration::from_millis(50));
    cx.run_until_parked();
    let svg_arrival_frame_ms = cx
        .update_window(handle, |_, window, cx| {
            view.update(cx, |v, cx| {
                v.tick += 1;
                cx.notify();
            });
            let t0 = Instant::now();
            window.render_frame(cx);
            t0.elapsed().as_secs_f64() * 1e3
        })
        .expect("svg arrival frame");

    // Let any remaining async emoji raster jobs settle, then warm up 5 frames.
    for _ in 0..5 {
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(30));
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| {
            view.update(cx, |v, cx| {
                v.tick += 1;
                cx.notify();
            });
            window.render_frame(cx);
        })
        .expect("warmup frame");
    }

    // Measure isolated `EmojiText::render` cost across 165 elements (excluding
    // Taffy flexbox layout and WGPU draw) over `frames` iterations.
    let mut render_only_samples = Vec::with_capacity(frames);
    for _ in 0..frames {
        let us = cx
            .update_window(handle, |_, window, cx| {
                view.update(cx, |v, cx| {
                    v.measure_render_only = true;
                    v.tick += 1;
                    cx.notify();
                });
                window.render_frame(cx);
                view.read(cx).last_render_only_us
            })
            .expect("render-only frame");
        render_only_samples.push(us);
    }
    render_only_samples.sort_by(f64::total_cmp);
    let render_only_median_us = render_only_samples[render_only_samples.len() / 2];

    // Switch back to full-frame layout + paint measurement across `frames` frames.
    cx.update_window(handle, |_, window, cx| {
        view.update(cx, |v, cx| {
            v.measure_render_only = false;
            v.tick += 1;
            cx.notify();
        });
        window.render_frame(cx);
    })
    .expect("restore full frame");

    let mut frame_ms_samples = Vec::with_capacity(frames);
    let mut total_ms = 0.0;
    for _ in 0..frames {
        let ms = cx
            .update_window(handle, |_, window, cx| {
                view.update(cx, |v, cx| {
                    v.tick += 1;
                    cx.notify();
                });
                let t0 = Instant::now();
                window.render_frame(cx);
                t0.elapsed().as_secs_f64() * 1e3
            })
            .expect("steady frame");
        frame_ms_samples.push(ms);
        total_ms += ms;
    }
    frame_ms_samples.sort_by(f64::total_cmp);
    let median_ms = frame_ms_samples[frame_ms_samples.len() / 2];
    let p95_ms = frame_ms_samples[(frame_ms_samples.len() * 95 / 100).min(frames - 1)];
    let mean_ms = total_ms / frames as f64;

    let report = json!({
        "emoji_font_ready": emoji_font_ready,
        "elements_per_frame": elements_per_frame,
        "frames": frames,
        "cold_frame_ms": (cold_frame_ms * 1000.0).round() / 1000.0,
        "svg_arrival_frame_ms": (svg_arrival_frame_ms * 1000.0).round() / 1000.0,
        "emoji_render_only_us": (render_only_median_us * 10.0).round() / 10.0,
        "steady_mean_ms": (mean_ms * 1000.0).round() / 1000.0,
        "steady_median_ms": (median_ms * 1000.0).round() / 1000.0,
        "steady_p95_ms": (p95_ms * 1000.0).round() / 1000.0,
        "highlights_120_spans_us": (highlights_us * 100.0).round() / 100.0,
        "segment_non_emoji_us": (segment_non_emoji_us * 1000.0).round() / 1000.0,
    });
    println!("BENCH {report}");
}
