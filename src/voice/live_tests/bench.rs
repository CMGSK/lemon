//! Measures a screen share end to end: a streamer encodes a scrolling page,
//! a local LiveKit server forwards it, and our own viewer decodes it and hands
//! each frame to the view. Prints one `BENCH {json}` line.
//!
//! Each run measures one setup, picked by the environment, because the codec
//! switches are read once per process:
//!
//! - `LEMON_BENCH_ENCODER`: `h264-gpu` (default), `h264-cpu`, `av1` or `vp9`
//! - `LEMON_BENCH_HEIGHT`: `1080` (default) or `1440`, at 16:9 and 60 fps
//! - `LEMON_BENCH_SECONDS`: how long to measure, 10 by default
//! - `LK_DISABLE_VAAPI_ENCODER=1` encodes AV1 and VP9 on the CPU
//! - `LK_DISABLE_VAAPI_DECODER=1` decodes on the CPU
//! - `LK_VAAPI_NO_DMABUF=1` decodes on the GPU but copies each frame back
//!
//! ```sh
//! LEMON_BENCH_ENCODER=av1 cargo test --release -- --ignored --nocapture live_tests::bench
//! ```

use std::time::{Duration, Instant};

use livekit::webrtc::stats::OutboundRtpStats;
use livekit::webrtc::video_source::VideoResolution;
use serde_json::json;

use super::content::ScrollingPage;
use super::metrics::Sample;
use super::{Server, Streamer, Viewer};
use crate::runtime::RUNTIME;
use crate::voice::connection::VoiceEvent;
use crate::voice::share::video_options;
use crate::voice::share_settings::{Encoder, ShareSettings};
use crate::voice::stats::VideoStats;

/// Enough for bandwidth estimation to reach the share's bitrate.
const RAMP_UP: Duration = Duration::from_secs(30);
const WARM_UP: Duration = Duration::from_secs(3);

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
    let seconds: u64 = env_number("LEMON_BENCH_SECONDS", 10);
    let size = VideoResolution {
        width: height * 16 / 9,
        height,
    };
    let settings = ShareSettings {
        encoder,
        ..ShareSettings::for_test_instance()
    };
    let options = video_options(settings, size.width, size.height);
    let max_bitrate = options.video_encoding.as_ref().expect("set").max_bitrate;
    let server = Server::start();
    RUNTIME.block_on(async {
        let before_join = Sample::now();
        let mut page = ScrollingPage::new(&size);
        let streamer =
            Streamer::join_feeding(&server, size.clone(), options, move |_| page.next_frame())
                .await;
        let mut viewer = Viewer::join(&server);
        viewer.watch_streamer().await;
        let ramp = Instant::now();
        let ramped = ramp_up(&streamer, max_bitrate as f64 * 0.9).await;
        let ramp_seconds = ramp.elapsed().as_secs_f64();
        viewer.frame_rate(WARM_UP).await;

        // The viewer's stats count from the start of the stream: the last
        // report before measuring is the baseline.
        let mut baseline = None;
        while let Ok(event) = viewer.events.try_recv() {
            if let VoiceEvent::Stats(_, stats) = event
                && let Some(video) = stats.video
            {
                baseline = Some(video);
            }
        }
        let start = Sample::now();
        let sent = streamer.outbound().await.expect("encoding");
        let sent_at = Instant::now();
        let shown = viewer.frame_rate(Duration::from_secs(seconds)).await;
        let sent_after = streamer.outbound().await.expect("encoding");
        let sent_for = sent_at.elapsed().as_secs_f64();
        let usage = Sample::now().usage_since(&start);
        let setup = start.usage_since(&before_join);
        let mut received = Vec::new();
        while let Ok(event) = viewer.events.try_recv() {
            if let VoiceEvent::Stats(_, stats) = event
                && let Some(video) = stats.video
            {
                received.push(video);
            }
        }
        let report = json!({
            "encoder_setting": format!("{encoder:?}"),
            "width": size.width,
            "height": size.height,
            "seconds": seconds,
            "env": {
                "LK_DISABLE_VAAPI_ENCODER": std::env::var("LK_DISABLE_VAAPI_ENCODER").ok(),
                "LK_DISABLE_VAAPI_DECODER": std::env::var("LK_DISABLE_VAAPI_DECODER").ok(),
                "LK_VAAPI_NO_DMABUF": std::env::var("LK_VAAPI_NO_DMABUF").ok(),
            },
            "max_bitrate": max_bitrate,
            "ramped_up": ramped,
            "ramp_seconds": ramp_seconds,
            "shown_fps": shown,
            "encode": encode(&sent, &sent_after, sent_for),
            "decode": decode(baseline.as_ref(), &received),
            "process": {
                "cpu_percent": usage.cpu_percent,
                "gpu_engine_percent": usage.engines,
                "rss_mib": usage.rss_mib,
                "peak_rss_mib": usage.peak_rss_mib,
                "vram_mib": usage.vram_mib,
                "gtt_mib": usage.gtt_mib,
                "setup_cpu_percent": setup.cpu_percent,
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

/// Waits for bandwidth estimation to allow `bitrate`. `false` if it never
/// did, which leaves the encoder dropping frames to fit.
async fn ramp_up(streamer: &Streamer, bitrate: f64) -> bool {
    tokio::time::timeout(RAMP_UP, async {
        loop {
            let target = streamer
                .outbound()
                .await
                .map(|rtp| rtp.outbound.target_bitrate);
            if target.is_some_and(|target| target >= bitrate) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    })
    .await
    .is_ok()
}

/// What the encoder did between two reports.
fn encode(before: &OutboundRtpStats, after: &OutboundRtpStats, seconds: f64) -> serde_json::Value {
    let (was, now) = (&before.outbound, &after.outbound);
    let frames = f64::from(now.frames_encoded - was.frames_encoded);
    let bytes = (after.sent.bytes_sent - before.sent.bytes_sent) as f64;
    json!({
        "implementation": now.encoder_implementation,
        "power_efficient": now.power_efficient_encoder,
        "fps": frames / seconds,
        "ms_per_frame": (now.total_encode_time - was.total_encode_time) / frames * 1000.0,
        "bitrate_mbps": bytes * 8.0 / seconds / 1e6,
        // Everything on the wire, headers included: the upload it costs.
        "wire_mbps": (bytes + (now.header_bytes_sent - was.header_bytes_sent) as f64) * 8.0 / seconds / 1e6,
        "target_mbps": now.target_bitrate / 1e6,
        "average_qp": (now.qp_sum - was.qp_sum) as f64 / frames,
        "sent_width": now.frame_width,
        "sent_height": now.frame_height,
        "key_frames": now.key_frames_encoded - was.key_frames_encoded,
        "frames_sent": now.frames_sent - was.frames_sent,
        // Frames over 2.5 times the average size, which the pacer spreads out.
        "huge_frames": now.huge_frames_sent - was.huge_frames_sent,
        "plis": now.pli_count - was.pli_count,
        "nacks": now.nack_count - was.nack_count,
        "retransmitted_kib": (now.retransmitted_bytes_sent - was.retransmitted_bytes_sent) as f64 / 1024.0,
        "send_delay_ms": (now.total_packet_send_delay - was.total_packet_send_delay)
            / (after.sent.packets_sent - before.sent.packets_sent).max(1) as f64
            * 1000.0,
        "quality_limitation": format!("{:?}", now.quality_limitation_reason),
    })
}

/// The viewer's per-second stats over the measured time: rates averaged,
/// counts since `baseline`.
fn decode(baseline: Option<&VideoStats>, seconds: &[VideoStats]) -> serde_json::Value {
    let mean = |pick: fn(&VideoStats) -> Option<f64>| {
        let values: Vec<f64> = seconds.iter().filter_map(pick).collect();
        (!values.is_empty()).then(|| values.iter().sum::<f64>() / values.len() as f64)
    };
    let last = seconds.last();
    let since =
        |pick: fn(&VideoStats) -> f64| last.map(|last| pick(last) - baseline.map_or(0.0, pick));
    json!({
        "implementation": last.and_then(|stats| stats.decoder.clone()),
        "hardware": last.and_then(|stats| stats.hardware),
        "codec": last.and_then(|stats| stats.codec.clone()),
        "fps": mean(|stats| stats.decoded_fps),
        "ms_per_frame": mean(|stats| stats.decode_ms),
        "convert_ms_per_frame": mean(|stats| stats.convert_ms),
        "output_fps": mean(|stats| stats.output_fps),
        "bitrate_mbps": mean(|stats| stats.bitrate.map(|bits| bits / 1e6)),
        "jitter_buffer_ms": mean(|stats| stats.jitter_buffer_ms),
        "freezes": since(|stats| f64::from(stats.freezes)),
        "freeze_ms": since(|stats| stats.freeze_duration * 1000.0),
        "frames_dropped": since(|stats| f64::from(stats.frames_dropped)),
        "key_frames": since(|stats| f64::from(stats.key_frames)),
        "plis": since(|stats| f64::from(stats.plis)),
        "nacks": since(|stats| f64::from(stats.nacks)),
        "packets_lost": since(|stats| stats.packets_lost as f64),
        "received_fps": mean(|stats| stats.received_fps),
        "samples": seconds.len(),
    })
}
