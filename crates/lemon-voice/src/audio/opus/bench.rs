use std::hint::black_box;
use std::time::Instant;

use serde_json::json;

use super::*;
use lemon_bench::{millis, process_cpu_ms, report, thread_count};

#[test]
#[ignore = "benchmark"]
fn opus_codec_benchmark() {
    let speakers = 15usize;
    let frames = 250usize;

    let mic_pcm: Vec<i16> = (0..FRAME_SAMPLES)
        .map(|i| ((i as f32 * 0.07).sin() * 10_000.0) as i16)
        .collect();
    let stereo_pcm: Vec<i16> = (0..FRAME_SAMPLES * 2)
        .map(|i| ((i as f32 * 0.04).sin() * 10_000.0) as i16)
        .collect();

    let threads_before = thread_count();
    let cpu0 = process_cpu_ms();
    let t_enc_setup = Instant::now();
    let mic_enc = OpusEncoder::new(1, 64_000, true).unwrap();
    let desk_enc = OpusEncoder::new(2, 128_000, false).unwrap();
    let enc_setup_ms = millis(t_enc_setup);

    let mut packets = Vec::with_capacity(frames);
    let t_enc = Instant::now();
    for _ in 0..frames {
        let (p, _) = mic_enc.encode_20ms(black_box(&mic_pcm)).unwrap();
        black_box(desk_enc.encode_20ms(black_box(&stereo_pcm)).unwrap());
        packets.push(p);
    }
    let enc_wall_ms = millis(t_enc);
    let enc_cpu_ms = process_cpu_ms() - cpu0;

    let decoded_total = Arc::new(AtomicU64::new(0));
    let cpu1 = process_cpu_ms();
    let t_dec_setup = Instant::now();
    let decoders: Vec<_> = (0..speakers)
        .map(|_| {
            let counter = decoded_total.clone();
            OpusDecoder::new(move |pcm| {
                black_box(pcm);
                counter.fetch_add(1, Ordering::Relaxed);
            })
            .unwrap()
        })
        .collect();
    let dec_setup_ms = millis(t_dec_setup);
    let peak_threads_delta = thread_count().saturating_sub(threads_before);

    let t_dec = Instant::now();
    for (i, pkt) in packets.iter().enumerate() {
        let pts_ns = i as u64 * 20_000_000;
        for dec in &decoders {
            dec.push(pkt.clone(), pts_ns).unwrap();
        }
        if i >= 2 {
            let target = ((i - 1) * speakers) as u64;
            let round_deadline = Instant::now() + std::time::Duration::from_secs(2);
            while decoded_total.load(Ordering::Relaxed) < target && Instant::now() < round_deadline
            {
                std::thread::yield_now();
            }
        }
    }
    let dec_wall_ms = millis(t_dec);
    let dec_cpu_ms = process_cpu_ms() - cpu1;

    let t_drop = Instant::now();
    drop(decoders);
    drop(mic_enc);
    drop(desk_enc);
    let teardown_ms = millis(t_drop);

    report(json!({
        "speakers": speakers,
        "frames_per_speaker": frames,
        "decoded_packets": decoded_total.load(Ordering::Relaxed),
        "peak_threads_delta": peak_threads_delta,
        "enc_setup_ms": enc_setup_ms,
        "enc_wall_ms": enc_wall_ms,
        "enc_cpu_ms": enc_cpu_ms,
        "dec_setup_ms": dec_setup_ms,
        "dec_wall_ms": dec_wall_ms,
        "dec_cpu_ms": dec_cpu_ms,
        "teardown_ms": teardown_ms,
    }));
}
