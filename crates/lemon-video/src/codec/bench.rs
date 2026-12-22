use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use str0m::format::Codec;

use super::{VideoDecoder, VideoEncoder};
use crate::settings::Encoder;
use lemon_bench::report;

const FRAMES: u64 = 45;
const WARM_UP: usize = 5;
const FRAME_INTERVAL: Duration = Duration::from_micros(16_667);

#[test]
#[ignore = "benchmark"]
fn decode_latency_at_60_fps() {
    gstreamer::init().unwrap();
    report(json!({
        "h264": latency(Encoder::H264Gpu, Codec::H264),
        "av1": latency(Encoder::Av1, Codec::Av1),
    }));
}

fn latency(encoder: Encoder, codec: Codec) -> Option<Value> {
    let packets = encoded(encoder, codec)?;
    let (sender, decoded) = mpsc::channel();
    let mut decoder = VideoDecoder::new(codec, move |frame| {
        let _ = sender.send((
            frame.decode_time.as_secs_f64() * 1e3,
            frame.dmabuf.is_some(),
        ));
    })
    .expect("open the decoder");

    let mut frames = Vec::new();
    for (index, (data, pts)) in packets.into_iter().enumerate() {
        let started = Instant::now();
        decoder.push(data, pts).expect("decode");
        let arrived = decoded.try_iter();
        if index < WARM_UP {
            arrived.for_each(drop);
        } else {
            frames.extend(arrived);
        }
        std::thread::sleep(FRAME_INTERVAL.saturating_sub(started.elapsed()));
    }
    while let Ok(frame) = decoded.recv_timeout(Duration::from_millis(80)) {
        frames.push(frame);
    }

    let mut times: Vec<f64> = frames.iter().map(|(time, _)| *time).collect();
    times.sort_by(f64::total_cmp);
    let count = times.len();
    Some(json!({
        "implementation": decoder.implementation(),
        "frames": count,
        "dmabuf_frames": frames.iter().filter(|(_, dmabuf)| *dmabuf).count(),
        "mean_ms": times.iter().sum::<f64>() / count as f64,
        "median_ms": times[count / 2],
        "p95_ms": times[count * 95 / 100],
        "max_ms": times[count - 1],
    }))
}

fn encoded(encoder: Encoder, codec: Codec) -> Option<Vec<(Arc<[u8]>, u64)>> {
    let (width, height) = (1280, 720);
    let encoder = VideoEncoder::new(encoder, width, height, 60, 4_000_000).ok()?;
    let luma = (width * height) as usize;
    let mut nv12 = vec![180; luma * 3 / 2];
    for pair in nv12[luma..].as_chunks_mut().0 {
        *pair = [100, 160];
    }
    encoder.force_keyframe();
    let packets = (0..FRAMES).map(|_| {
        let packet = encoder.encode_nv12(&nv12).expect("encode");
        let data = match codec {
            Codec::H264 => without_delimiters(&packet.data).into(),
            _ => packet.data,
        };
        (data, packet.pts_ns)
    });
    Some(packets.collect())
}

fn without_delimiters(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut i = 0;
    while i < data.len() {
        if i + 4 < data.len() && data[i..i + 4] == [0, 0, 0, 1] && (data[i + 4] & 0x1f) == 9 {
            let mut end = i + 5;
            while end + 3 < data.len()
                && data[end..end + 4] != [0, 0, 0, 1]
                && data[end..end + 3] != [0, 0, 1]
            {
                end += 1;
            }
            i = end;
        } else {
            out.push(data[i]);
            i += 1;
        }
    }
    out
}
