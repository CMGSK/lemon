//! Release benchmark for PR 7: STFT, MakeUpGain, PlaybackMixer (10 speakers),
//! Speaking detection, desktop_audio Graph routing, and optional DPDFNet.

use std::hint::black_box;
use std::time::Instant;

use super::denoiser::Denoiser;
use super::gain::MakeUpGain;
use super::model::Dpdfnet;
use super::stft::Stft;
use crate::voice::audio_io::PlaybackMixer;
use crate::voice::desktop_audio::routing::{Graph, Props};
use crate::voice::speaking::Speaking;
use crate::voice::types::TrackSid;

#[test]
#[ignore]
fn denoise_and_mixer_benchmark() {
    // 1. STFT: 10,000 hops (100 seconds of 48 kHz mono mic audio, 480 samples/hop)
    let mut stft = Stft::new(960);
    let base_hop: Vec<f32> = (0..480).map(|i| (i as f32 * 0.037).sin() * 0.3).collect();
    let mut hop = base_hop.clone();
    let t_stft = Instant::now();
    for _ in 0..10_000 {
        hop.copy_from_slice(&base_hop);
        stft.process(&mut hop, |spec| {
            black_box(spec);
        });
        black_box(&hop);
    }
    let stft_10k_ms = t_stft.elapsed().as_secs_f64() * 1e3;

    // 2. MakeUpGain: 50,000 hops (500 seconds of audio)
    let mut gain = MakeUpGain::new(480, 48_000);
    let t_gain = Instant::now();
    for _ in 0..50_000 {
        hop.copy_from_slice(&base_hop);
        gain.apply(&mut hop, true);
        black_box(&hop);
    }
    let gain_50k_ms = t_gain.elapsed().as_secs_f64() * 1e3;

    // 3. PlaybackMixer: 10 active remote speakers, 2,500 x 20 ms stereo packets
    //    pushed + mixed in 256-sample PipeWire callbacks (50 seconds simulated).
    let mixer = PlaybackMixer::default();
    let sids: Vec<TrackSid> = (0..10)
        .map(|i| TrackSid::from(format!("TR_speaker_{i}")))
        .collect();
    for sid in &sids {
        mixer.set_track_gain(sid, 1.0, true);
    }
    let packet_pcm: Vec<i16> = (0..1920)
        .map(|i| ((i as f32 * 0.05).sin() * 12_000.0) as i16)
        .collect();
    let mut out_buf = [0.0f32; 512]; // 256 stereo frames = 5.33 ms callback
    // Pre-fill jitter buffer
    for _ in 0..3 {
        for sid in &sids {
            mixer.push_remote_pcm(sid, &packet_pcm);
        }
    }
    let t_mix = Instant::now();
    for _ in 0..2_500 {
        for sid in &sids {
            mixer.push_remote_pcm(sid, &packet_pcm);
        }
        // ~4 callbacks per 20 ms packet (4 * 512 = 2048 >= 1920)
        for _ in 0..3 {
            out_buf.fill(0.0);
            mixer.mix(&mut out_buf);
            black_box(&out_buf);
        }
        out_buf[..384].fill(0.0);
        mixer.mix(&mut out_buf[..384]);
        black_box(&out_buf[..384]);
    }
    let mixer_10spk_ms = t_mix.elapsed().as_secs_f64() * 1e3;

    // 4. Speaking detection: 10 speakers x 5,000 packets (100 seconds of audio)
    let speaking = Speaking::default();
    let handles: Vec<_> = (0..10)
        .map(|i| speaking.register(&format!("conn_{i}")))
        .collect();
    let t_speak = Instant::now();
    for _ in 0..5_000 {
        for h in &handles {
            h.note_remote(&packet_pcm);
        }
    }
    let speaking_50k_ms = t_speak.elapsed().as_secs_f64() * 1e3;

    // 5. desktop_audio::routing::Graph::links with 50 nodes + 200 ports x 5,000 calls
    let mut graph = Graph::default();
    let mk = |pairs: &[(&str, &str)]| -> Props {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    };
    graph.add_node(
        1,
        mk(&[
            ("node.name", "lemon-screen-audio-999"),
            ("media.class", "Stream/Input/Audio"),
        ]),
    );
    graph.add_port(
        1000,
        &mk(&[
            ("node.id", "1"),
            ("port.direction", "in"),
            ("audio.channel", "FL"),
        ]),
    );
    graph.add_port(
        1001,
        &mk(&[
            ("node.id", "1"),
            ("port.direction", "in"),
            ("audio.channel", "FR"),
        ]),
    );
    for n in 2..52u32 {
        let pid = (1000 + n).to_string();
        graph.add_node(
            n,
            mk(&[
                ("media.class", "Stream/Output/Audio"),
                ("application.process.id", &pid),
            ]),
        );
        let nid = n.to_string();
        for p in 0..4u32 {
            let ch = match p {
                0 => "FL",
                1 => "FR",
                2 => "RL",
                _ => "RR",
            };
            graph.add_port(
                n * 10 + p,
                &mk(&[
                    ("node.id", &nid),
                    ("port.direction", "out"),
                    ("audio.channel", ch),
                ]),
            );
        }
    }
    let t_route = Instant::now();
    for _ in 0..5_000 {
        black_box(graph.links("lemon-screen-audio-999", 999));
    }
    let routing_5k_ms = t_route.elapsed().as_secs_f64() * 1e3;

    // 6. Optional DPDFNet benchmark if the cached model is present on disk
    let model_path = dirs::cache_dir().map(|d| d.join("lemon/models/dpdfnet2_48khz_hr.onnx"));
    let (dpdf_speech_ms, dpdf_silence_ms) = match model_path.filter(|p| p.is_file()) {
        Some(path) => {
            let model = Dpdfnet::load(&path).expect("load cached DPDFNet");
            let mut denoiser = Denoiser::new(model);
            // Warmup
            for _ in 0..5 {
                hop.copy_from_slice(&base_hop);
                denoiser.process(&mut hop, 48_000, true);
            }
            let t_sp = Instant::now();
            for _ in 0..200 {
                hop.copy_from_slice(&base_hop);
                denoiser.process(&mut hop, 48_000, true);
                black_box(&hop);
            }
            let sp_ms = t_sp.elapsed().as_secs_f64() * 1e3;

            let mut silent = [0.0f32; 480];
            let t_si = Instant::now();
            for _ in 0..200 {
                silent.fill(0.0);
                denoiser.process(&mut silent, 48_000, true);
                black_box(&silent);
            }
            let si_ms = t_si.elapsed().as_secs_f64() * 1e3;
            (Some(sp_ms), Some(si_ms))
        }
        None => (None, None),
    };

    println!(
        "BENCH {{\"stft_10k_ms\":{:.3},\"gain_50k_ms\":{:.3},\"mixer_10spk_ms\":{:.3},\"speaking_50k_ms\":{:.3},\"routing_5k_ms\":{:.3},\"dpdf_speech_200_ms\":{},\"dpdf_silence_200_ms\":{}}}",
        stft_10k_ms,
        gain_50k_ms,
        mixer_10spk_ms,
        speaking_50k_ms,
        routing_5k_ms,
        dpdf_speech_ms.map_or_else(|| "null".into(), |v| format!("{v:.3}")),
        dpdf_silence_ms.map_or_else(|| "null".into(), |v| format!("{v:.3}")),
    );
}
