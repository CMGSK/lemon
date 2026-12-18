//! End-to-end benchmark for inline video / GIFV playback:
//! 1. GStreamer 1080p60 -> 400x225 decode+scale+convert process CPU time, plus
//!    UI-thread `open()` and `drop()` call latency.
//! 2. Headless GPUI `ChatTimelineView` (25 rich messages + 1 playing `ClipFrame`)
//!    measuring parent timeline re-renders and per-frame UI render cost across
//!    incoming video frames using `gpui-kit`'s `HeadlessAppContext`.
//!
//! ```sh
//! nix develop -c bench/inline_video.sh
//! ```

use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AppContext as _, Bounds, Context, HeadlessAppContext, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Window, WindowBounds, WindowOptions, assets, div, init, open_window,
    platform, px, size,
};
use gstreamer as gst;
use serde_json::json;

use super::pipeline::{AudioOut, Options, Signal};
use super::player::Player;
use super::sound::Sound;
use super::state::{Event, Playback, PlayerState};
use crate::components::chat::{Clip, ClipFrame, Picture};
use crate::components::emoji_text::EmojiText;
use crate::fonts;
use crate::markup::{Rich, Span, SpanKind};

fn process_cpu_ms() -> f64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    unsafe {
        libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut ts);
    }
    ts.tv_sec as f64 * 1e3 + ts.tv_nsec as f64 / 1e6
}

/// Generates a 2-second 1920x1080 @ 60 fps MP4 clip (120 frames).
fn make_1080p60_clip(dir: &Path) -> String {
    let path = dir.join("clip_1080p60.mp4");
    let status = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y"])
        .args([
            "-f",
            "lavfi",
            "-i",
            "testsrc2=duration=2:size=1920x1080:rate=60",
        ])
        .args([
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-an",
        ])
        .arg(&path)
        .status()
        .expect("run ffmpeg from dev shell");
    assert!(status.success(), "ffmpeg failed to generate 1080p60 clip");
    gst::glib::filename_to_uri(&path, None)
        .expect("file uri")
        .into()
}

/// Realistic chat timeline view hosting 25 rich message rows plus 1 playing
/// inline `ClipFrame`, counting how many times the parent view re-renders.
struct ChatTimelineView {
    messages: Vec<(SharedString, Rich)>,
    clip: Clip,
    renders: Arc<AtomicUsize>,
}

impl ChatTimelineView {
    fn new(clip_uri: String, renders: Arc<AtomicUsize>) -> Self {
        let messages = (0..25)
            .map(|i| {
                let author = SharedString::from(format!("🔥User-{i}"));
                let text = format!(
                    "\u{2005}\u{2060}@Ame\u{00A0}Chan\u{2005} message #{i} check https://fluxer.com/m/{i} 🚀✨"
                );
                let mention_end = "\u{2005}\u{2060}@Ame\u{00A0}Chan\u{2005}".len();
                let url_start = text.find("https://").unwrap();
                let url_end = text[url_start..].find(' ').unwrap() + url_start;
                let rich = Rich {
                    text: text.into(),
                    spans: Arc::from([
                        Span {
                            range: 0..mention_end,
                            kind: SpanKind::Mention(None),
                        },
                        Span {
                            range: url_start..url_end,
                            kind: SpanKind::Link(format!("https://fluxer.com/m/{i}").into()),
                        },
                    ]),
                };
                (author, rich)
            })
            .collect();

        let clip = Clip {
            url: clip_uri.into(),
            still: Picture {
                name: SharedString::from("clip.mp4"),
                still: SharedString::default(),
                animated: None,
                size: size(px(400.), px(225.)),
                full: None,
            },
            mode: Playback::Loop,
            page: None,
        };
        Self {
            messages,
            clip,
            renders,
        }
    }
}

impl Render for ChatTimelineView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.renders.fetch_add(1, Ordering::Relaxed);
        div()
            .size_full()
            .flex()
            .flex_col()
            .text_sm()
            .children(self.messages.iter().enumerate().map(|(i, (author, rich))| {
                div()
                    .flex()
                    .flex_col()
                    .child(EmojiText::new(author.clone()))
                    .child(EmojiText::message(("msg", i), rich.clone()))
            }))
            .child(ClipFrame::new("inline-clip", self.clip.clone()).playing(true))
    }
}

#[core::prelude::v1::test]
#[ignore = "benchmark: measures 1080p60 GStreamer sink CPU, open/drop latency, and GPUI timeline isolation"]
fn inline_video_benchmark() {
    assert!(super::available(), "GStreamer elements missing");
    let dir = tempfile::tempdir().expect("tempdir");
    let uri = make_1080p60_clip(dir.path());

    // --- Part 1: GStreamer 1080p60 -> inline (400x225) & fullscreen (1920x1080) ---
    let run_pipeline = |target_size: (u32, u32)| {
        let uri = uri.clone();
        crate::runtime::RUNTIME.block_on(async move {
            let options = Options {
                playback: Playback::Watch,
                size: target_size,
                audio: AudioOut::Discard,
            };
            let (mut player, mut signals) = Player::new(uri, options, Sound::default());

            let cpu0 = process_cpu_ms();
            let t_open = Instant::now();
            player.handle(Event::Play);
            let open_us = t_open.elapsed().as_secs_f64() * 1e6;

            let mut frames = 0usize;
            let deadline = Instant::now() + Duration::from_secs(15);
            while *player.state() != PlayerState::Ended && Instant::now() < deadline {
                let left = deadline.saturating_duration_since(Instant::now());
                let Ok(Some(signal)) = tokio::time::timeout(left, signals.next()).await else {
                    break;
                };
                match signal {
                    Signal::Frame => {
                        if player.take_frame().is_some() {
                            frames += 1;
                        }
                    }
                    Signal::Settled => player.settled(),
                    Signal::Event(event) => player.handle(event),
                    #[allow(unreachable_patterns)]
                    other => handle_extra_signal(&mut player, other),
                }
            }
            let cpu_ms = process_cpu_ms() - cpu0;

            let t_drop = Instant::now();
            drop(player);
            let drop_us = t_drop.elapsed().as_secs_f64() * 1e6;

            tokio::time::sleep(Duration::from_millis(150)).await;
            (cpu_ms, frames, open_us, drop_us)
        })
    };

    let (inline_cpu_ms, inline_frames, open_us, drop_us) = run_pipeline((400, 225));
    let (fullscreen_cpu_ms, fullscreen_frames, _, _) = run_pipeline((1920, 1080));

    // --- Part 2: Headless GPUI ChatTimelineView with playing inline ClipFrame ---
    let mut cx = HeadlessAppContext::with_platform(
        platform::current_platform(true).text_system(),
        Arc::new(assets::AllAssets),
        platform::current_headless_renderer,
    );
    cx.update(|cx| {
        init(cx);
        fonts::init(cx);
    });

    let renders = Arc::new(AtomicUsize::new(0));
    let renders_view = renders.clone();
    let uri_ui = uri.clone();
    let (handle, _) = cx
        .update(|cx| {
            open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Default::default(),
                        size: size(px(1280.), px(900.)),
                    })),
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                cx,
                |_, cx| cx.new(|_| ChatTimelineView::new(uri_ui, renders_view)),
            )
        })
        .expect("open headless window");

    // First frame mounts `ClipFrame` and starts playback; settle until frames flow.
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .expect("initial frame");
    for _ in 0..20 {
        std::thread::sleep(Duration::from_millis(20));
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| {
            let _ = window.draw(cx);
        })
        .expect("settle frame");
    }

    // Measure 60 video ticks (~1 second at 60 fps) using `window.draw(cx)`
    // (preserving gpui-fast's retained render tree, matching production frames):
    // counts parent `ChatTimelineView` re-renders AND UI-thread draw cost.
    let renders_before = renders.load(Ordering::Relaxed);
    let mut ui_frame_ms = Vec::with_capacity(60);
    for _ in 0..60 {
        std::thread::sleep(Duration::from_millis(16));
        let t0 = Instant::now();
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| {
            let _ = window.draw(cx);
        })
        .expect("playback frame");
        ui_frame_ms.push(t0.elapsed().as_secs_f64() * 1e3);
    }
    let timeline_renders_during_60_frames = renders.load(Ordering::Relaxed) - renders_before;
    ui_frame_ms.sort_by(f64::total_cmp);
    let ui_median_ms = ui_frame_ms[ui_frame_ms.len() / 2];
    let ui_total_ms: f64 = ui_frame_ms.iter().sum();

    let report = json!({
        "inline_frames": inline_frames,
        "inline_cpu_ms": (inline_cpu_ms * 100.0).round() / 100.0,
        "fullscreen_frames": fullscreen_frames,
        "fullscreen_cpu_ms": (fullscreen_cpu_ms * 100.0).round() / 100.0,
        "open_call_us": (open_us * 10.0).round() / 10.0,
        "drop_call_us": (drop_us * 10.0).round() / 10.0,
        "timeline_renders_in_60_frames": timeline_renders_during_60_frames,
        "ui_frame_median_ms": (ui_median_ms * 1000.0).round() / 1000.0,
        "ui_60_frames_total_ms": (ui_total_ms * 100.0).round() / 100.0,
    });
    println!("BENCH {report}");
}

fn handle_extra_signal(player: &mut Player, signal: Signal) {
    if let Signal::Opened { result, size } = signal {
        player.finish_open(result, size);
    }
}
