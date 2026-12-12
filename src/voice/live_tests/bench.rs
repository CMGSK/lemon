//! End-to-end screen share benchmark on the pure-Rust WebRTC stack.
//!
//! ```sh
//! LEMON_BENCH_ENCODER=av1 cargo test --release -- --ignored --nocapture live_tests::bench
//! ```

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use serde_json::json;

use super::content::ScrollingPage;
use super::metrics::Sample;
use super::{Server, Streamer, Viewer};
use crate::runtime::RUNTIME;
use crate::voice::connection::VoiceEvent;
use crate::voice::share_settings::{Encoder, ShareSettings};
use crate::voice::stats::VideoStats;
use crate::voice::types::VideoResolution;

const WARM_UP: Duration = Duration::from_secs(2);

#[test]
#[ignore = "benchmark: needs livekit-server"]
fn screen_share_pipeline() {
    let encoder = match std::env::var("LEMON_BENCH_ENCODER").as_deref() {
        Ok("h264-cpu") => Encoder::H264Cpu,
        Ok("av1") => Encoder::Av1,
        Ok("vp9") => Encoder::Vp9,
        _ => Encoder::H264Gpu,
    };
    let height: u32 = env_number("LEMON_BENCH_HEIGHT", 1080);
    let seconds: u64 = env_number("LEMON_BENCH_SECONDS", 5);
    let size = VideoResolution {
        width: height * 16 / 9,
        height,
    };
    let settings = ShareSettings {
        encoder,
        ..ShareSettings::for_test_instance()
    };
    let max_bitrate = settings.bitrate(size.width, size.height);
    let server = Server::start();
    RUNTIME.block_on(async {
        let mut page = ScrollingPage::new(size.width, size.height);
        let streamer =
            Streamer::join_feeding(&server, size, settings, move |_| page.next_frame()).await;
        let mut viewer = Viewer::join(&server);
        viewer.watch_streamer().await;
        viewer.frame_rate(WARM_UP).await;

        while viewer.events.try_recv().is_ok() {}
        let start = Sample::now();
        let t0 = Instant::now();
        let f0 = streamer.counters.frames_encoded.load(Ordering::Relaxed);
        let b0 = streamer.counters.bytes_sent.load(Ordering::Relaxed);
        let e0 = streamer.counters.encode_time_ns.load(Ordering::Relaxed);

        let shown = viewer.frame_rate(Duration::from_secs(seconds)).await;
        let elapsed = t0.elapsed().as_secs_f64();
        let usage = Sample::now().usage_since(&start);

        let df = streamer.counters.frames_encoded.load(Ordering::Relaxed) - f0;
        let db = streamer.counters.bytes_sent.load(Ordering::Relaxed) - b0;
        let de = streamer.counters.encode_time_ns.load(Ordering::Relaxed) - e0;

        let mut received: Vec<VideoStats> = Vec::new();
        while let Ok(event) = viewer.events.try_recv() {
            if let VoiceEvent::Stats(_, stats) = event
                && let Some(video) = stats.video
            {
                received.push(video);
            }
        }
        let last = received.last();
        let report = json!({
            "stack": "pure-rust str0m + livekit-signaling + gstreamer",
            "encoder_setting": format!("{encoder:?}"),
            "width": size.width,
            "height": size.height,
            "seconds": elapsed,
            "max_bitrate": max_bitrate,
            "shown_fps": shown,
            "encode": {
                "implementation": streamer.implementation.lock().unwrap().clone(),
                "fps": df as f64 / elapsed,
                "ms_per_frame": (de as f64 / df.max(1) as f64) / 1e6,
                "bitrate_mbps": db as f64 * 8.0 / elapsed / 1e6,
            },
            "decode": {
                "implementation": last.and_then(|s| s.decoder.clone()),
                "hardware": last.and_then(|s| s.hardware),
                "dmabuf": last.and_then(|s|s.dmabuf),
                "codec": last.and_then(|s| s.codec.clone()),
                "decode_ms": last.and_then(|s| s.decode_ms),
                "samples": received.len(),
            },
            "process": {
                "cpu_percent": usage.cpu_percent,
                "gpu_engine_percent": usage.engines,
                "rss_mib": usage.rss_mib,
                "peak_rss_mib": usage.peak_rss_mib,
                "vram_mib": usage.vram_mib,
                "gtt_mib": usage.gtt_mib,
            },
        });
        println!("BENCH {report}");
    });
}

fn env_number<T: std::str::FromStr>(name: &str, default: T) -> T {
    std::env::var(name)
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(default)
}
