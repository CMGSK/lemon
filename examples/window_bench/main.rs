//! Shows a screen share in a window laid out like the voice view, measures
//! what it costs to keep on screen, prints one `BENCH {json}` line and quits.
//! Built against today's tree and against the commit before gpui-fast, it
//! compares the two UI stacks on the same work.
//!
//! - `LEMON_BENCH_PATH`: `image` (default) hands each frame to GPUI as a new
//!   image, as the app did before the stream surface; `hidden` takes the
//!   frames and draws none, for what the window costs when something else
//!   draws the stream.
//! - `LEMON_BENCH_HEIGHT`: 1080 (default) or 1440, at 16:9 and 60 fps.
//! - `LEMON_BENCH_SECONDS`: how long to measure, 10 by default.
//!
//! Run it in a compositor of its own, so nothing shows on screen:
//!
//! ```sh
//! gamescope --backend headless --expose-wayland -W 1920 -H 1080 -r 60 -- \
//!     env -u DISPLAY target/release/examples/window_bench
//! ```

#[path = "../../crates/lemon-voice/src/live_tests/content.rs"]
mod content;
mod feed;
mod images;
#[path = "../../crates/lemon-voice/src/live_tests/metrics.rs"]
mod metrics;
mod pacing;
mod runtime;
mod threads;
mod view;

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::*;
use serde_json::json;

#[derive(Clone, Copy, Debug)]
pub struct VideoResolution {
    pub width: u32,
    pub height: u32,
}

use metrics::Sample;
use pacing::Pacing;
use view::BenchView;

/// Gives up waiting for a steady frame rate after this long.
const WARM_UP_LIMIT: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Path {
    Image,
    Hidden,
}

#[derive(Clone, Debug)]
pub struct Options {
    pub path: Path,
    pub size: VideoResolution,
    pub seconds: u64,
}

impl Options {
    fn from_env() -> Self {
        let path = match std::env::var("LEMON_BENCH_PATH").as_deref() {
            Ok("hidden") => Path::Hidden,
            _ => Path::Image,
        };
        let height: u32 = env_number("LEMON_BENCH_HEIGHT", 1080);
        Self {
            path,
            size: VideoResolution {
                width: height * 16 / 9,
                height,
            },
            seconds: env_number("LEMON_BENCH_SECONDS", 10),
        }
    }
}

fn env_number<T: std::str::FromStr>(name: &str, default: T) -> T {
    std::env::var(name)
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(default)
}

fn main() {
    let options = Options::from_env();
    let pacing = Arc::new(Pacing::default());
    application()
        .with_assets(assets::AllAssets)
        .run(move |cx| {
            init(cx);
            let bounds = Bounds::centered(None, size(px(1600.), px(900.)), cx);
            let window = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..WindowOptions::default()
            };
            let view_options = options.clone();
            let view_pacing = pacing.clone();
            let window_task = open_window(window, cx, move |_, cx| {
                cx.new(|cx| BenchView::new(&view_options, view_pacing, cx))
            });
            cx.spawn(async move |cx| {
                let (_, view) = window_task.await.expect("open the window");
                let fed = view.read_with(cx, |view, _| view.fed());
                let warm_up = warm_up(&fed, cx).await;
                let (start, threads) = (Sample::now(), threads::sample());
                let fed_before = fed.count();
                cx.background_executor()
                    .timer(Duration::from_secs(options.seconds))
                    .await;
                let fed_after = fed.count();
                let usage = Sample::now().usage_since(&start);
                let thread_usage = threads::sample().usage_since(&threads);
                let seconds = options.seconds as f64;
                let report = json!({
                    "path": format!("{:?}", options.path),
                    "width": options.size.width,
                    "height": options.size.height,
                    "seconds": options.seconds,
                    "warm_up_seconds": warm_up.as_secs_f64(),
                    "fed_fps": (fed_after - fed_before) as f64 / seconds,
                    "shown": pacing.between(start.at(), start.at() + Duration::from_secs(options.seconds)),
                    "process": {
                        "cpu_percent": usage.cpu_percent,
                        "gpu_engine_percent": usage.engines,
                        "rss_mib": usage.rss_mib,
                        "peak_rss_mib": usage.peak_rss_mib,
                        "vram_mib": usage.vram_mib,
                        "gtt_mib": usage.gtt_mib,
                    },
                    "main_thread_cpu_percent": thread_usage.main,
                    "threads": thread_usage.busiest(10),
                });
                println!("BENCH {report}");
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
}

/// Waits for three seconds in a row at full frame rate, and says how long
/// that took.
async fn warm_up(fed: &feed::Fed, cx: &mut AsyncApp) -> Duration {
    let started = Instant::now();
    let (mut last, mut steady) = (fed.count(), 0);
    while steady < 3 && started.elapsed() < WARM_UP_LIMIT {
        cx.background_executor().timer(Duration::from_secs(1)).await;
        let now = fed.count();
        steady = if now - last >= 57 { steady + 1 } else { 0 };
        last = now;
    }
    started.elapsed()
}
