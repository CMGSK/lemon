//! GStreamer hardware (VA-API) and software video encoder/decoder pipelines
//! with zero-copy `VAMemory` encode and DMA-BUF decode export.

mod decoder;
mod keyframe;

pub use decoder::{DecodedVideoFrame, VideoDecoder};
pub use keyframe::is_keyframe;

mod backend;
mod dmabuf;
mod encoder;
pub(super) use backend::same_va_display;
pub use backend::will_encode_on_gpu;
pub use encoder::VideoEncoder;
#[cfg(test)]
mod tests {
    use str0m::format::Codec;

    use super::is_keyframe;

    #[test]
    fn keyframes_are_detected_across_codecs() {
        // H.264 SPS + IDR vs non-IDR slice.
        assert!(is_keyframe(
            Codec::H264,
            &[0, 0, 0, 1, 0x67, 0x42, 0, 0, 0, 1, 0x65, 0x88]
        ));
        assert!(!is_keyframe(Codec::H264, &[0, 0, 0, 1, 0x41, 0x9a]));
        // AV1 TD + Sequence Header vs Frame OBU alone.
        assert!(is_keyframe(Codec::Av1, &[0x12, 0x00, 0x0a, 0x02, 1, 2]));
        assert!(!is_keyframe(Codec::Av1, &[0x12, 0x00, 0x32, 0x02, 1, 2]));
        // VP9 profile 0 & 3 keyframes vs deltas, show_existing_frame, garbage.
        assert!(is_keyframe(Codec::Vp9, &[0b1000_0010]));
        assert!(!is_keyframe(Codec::Vp9, &[0b1000_0110]));
        assert!(is_keyframe(Codec::Vp9, &[0b1011_0001]));
        assert!(!is_keyframe(Codec::Vp9, &[0b1011_0011]));
        assert!(!is_keyframe(Codec::Vp9, &[0b1000_1000]));
        assert!(!is_keyframe(Codec::Vp9, &[]));
        // VP8 bit 0 == 0 is keyframe.
        assert!(is_keyframe(Codec::Vp8, &[0x10, 0x00]));
        assert!(!is_keyframe(Codec::Vp8, &[0x11, 0x00]));
    }

    /// Run on an NVIDIA Linux machine to verify NVENC + NVDEC end-to-end:
    /// ```
    /// cargo test -- --ignored --nocapture voice::video::tests::nvcodec
    /// ```
    #[test]
    #[ignore = "needs NVIDIA NVENC/NVDEC"]
    fn nvcodec_encodes_and_decodes_on_nvidia() {
        use std::sync::mpsc;
        use std::time::Duration;

        use super::{VideoDecoder, VideoEncoder, backend::nv_encoder_factory};
        use crate::voice::Nv12Frame;
        use crate::voice::share_settings::Encoder;

        gstreamer::init().unwrap();
        assert!(
            nv_encoder_factory(Codec::H264).is_some(),
            "nvh264enc not found — check that NVIDIA driver + libcuda.so.1 are visible to GStreamer"
        );
        assert!(
            gstreamer::ElementFactory::find("nvh264dec").is_some(),
            "nvh264dec not found — check gst-plugins-bad nvcodec + libcuda.so.1"
        );

        let (width, height, fps) = (1280u32, 720u32, 60u32);
        let y_len = (width * height) as usize;
        let uv_len = (width * height / 2) as usize;
        let mut nv12 = vec![200u8; y_len + uv_len];
        for pair in nv12[y_len..].as_chunks_mut::<2>().0 {
            pair[0] = 90;
            pair[1] = 180;
        }

        let mut cases = vec![(Encoder::H264Gpu, Codec::H264)];
        if nv_encoder_factory(Codec::Av1).is_some()
            && gstreamer::ElementFactory::find("nvav1dec").is_some()
        {
            cases.push((Encoder::Av1, Codec::Av1));
        } else {
            eprintln!("nvcodec: skipping AV1 (nvav1enc/nvav1dec require RTX 40/50 series)");
        }

        for (setting, codec) in cases {
            let enc = VideoEncoder::new(setting, width, height, fps, 4_000_000)
                .expect("start NVENC encoder");
            assert!(
                enc.implementation().starts_with("NVENC "),
                "expected NVENC, got {}",
                enc.implementation()
            );

            let (tx, rx) = mpsc::channel();
            let mut dec = VideoDecoder::new(codec, move |frame| {
                let _ = tx.send(frame);
            })
            .expect("start NVDEC decoder");
            assert!(dec.hardware(), "expected hardware NVDEC decoder");
            assert!(
                dec.implementation().starts_with("NVDEC "),
                "expected NVDEC, got {}",
                dec.implementation()
            );

            let mut encode_total = Duration::ZERO;
            let mut decode_total = Duration::ZERO;
            let mut decoded_count = 0usize;
            for i in 0..20u64 {
                if i == 5 {
                    enc.set_bitrate(1_500_000);
                }
                if i == 10 {
                    enc.force_keyframe();
                }
                if i == 15 {
                    enc.set_bitrate(4_000_000);
                }
                let pkt = enc.encode_nv12(&nv12).expect("NVENC encode frame");
                assert!(!pkt.data.is_empty(), "{codec:?} empty packet at frame {i}");
                if i == 0 || i == 10 {
                    assert!(
                        is_keyframe(codec, &pkt.data),
                        "{codec:?} frame {i} was not a keyframe"
                    );
                }
                encode_total += pkt.encode_time;
                dec.push(pkt.data, pkt.pts_ns).expect("NVDEC push packet");
            }

            for _ in 0..20 {
                match rx.recv_timeout(Duration::from_secs(2)) {
                    Ok(frame) => {
                        assert_eq!((frame.width, frame.height), (width, height));
                        decode_total += frame.decode_time;
                        let nv = Nv12Frame::from_decoded(frame);
                        let [(y, stride_y), _] = nv.planes();
                        let center_y = y[(height / 2 * stride_y + width / 2) as usize];
                        assert!(
                            (180..=220).contains(&center_y),
                            "{codec:?} unexpected decoded luma {center_y} (expected ~200)"
                        );
                        decoded_count += 1;
                    }
                    Err(_) => break,
                }
            }
            assert!(
                decoded_count >= 18,
                "{codec:?}: only decoded {decoded_count}/20 frames"
            );
            eprintln!(
                "{} -> {}: {decoded_count}/20 frames, avg encode {:.2} ms, avg decode {:.2} ms",
                enc.implementation(),
                dec.implementation(),
                encode_total.as_secs_f64() * 1000.0 / 20.0,
                decode_total.as_secs_f64() * 1000.0 / decoded_count as f64,
            );
        }
    }

    #[test]
    #[ignore = "prints local GStreamer/GPU/DMA-BUF/decoder-teardown diagnostics"]
    fn nvidia_diagnostics() {
        use super::*;
        use crate::voice::share_settings::Encoder;
        use gstreamer as gst;
        use std::sync::mpsc;
        use std::time::Duration;

        gst::init().unwrap();
        let (maj, min, mic, nano) = gst::version();
        eprintln!("GStreamer: {maj}.{min}.{mic}.{nano}");

        let elements = [
            "nvh264enc",
            "nvautogpuh264enc",
            "nvav1enc",
            "nvautogpuav1enc",
            "nvh264dec",
            "nvav1dec",
            "nvvp9dec",
            "nvvp8dec",
            "vapostproc",
            "vah264enc",
            "vaav1enc",
            "vah264dec",
            "glupload",
            "glcolorscale",
            "glcolorconvert",
            "gldownload",
            "videocrop",
            "videoscale",
        ];
        let present: Vec<&str> = elements
            .into_iter()
            .filter(|name| gst::ElementFactory::find(name).is_some())
            .collect();
        eprintln!("GStreamer elements present: {present:?}");
        eprintln!(
            "will_encode_on_gpu: H264Gpu={}, Av1={}",
            will_encode_on_gpu(Encoder::H264Gpu),
            will_encode_on_gpu(Encoder::Av1),
        );

        #[cfg(target_os = "linux")]
        eprint!(
            "GPU capture probe:\n{}",
            crate::voice::screen_capture::gpu_debug_probe()
        );

        // Exercise rapid open -> decode -> drop cycles on H.264 to check for
        // teardown crashes in NVDEC/VA-API `set_state(Null)`.
        let (w, h) = (640u32, 360u32);
        let mut nv12 = vec![180u8; (w * h) as usize];
        nv12.resize((w * h * 3 / 2) as usize, 128);
        let enc =
            VideoEncoder::new(Encoder::H264Gpu, w, h, 30, 2_000_000).expect("open H.264 encoder");
        eprintln!("H.264 encoder: {}", enc.implementation());
        for cycle in 0..3 {
            let (tx, rx) = mpsc::channel();
            let mut dec = VideoDecoder::new(Codec::H264, move |frame| {
                let _ = tx.send(frame);
            })
            .expect("open H.264 decoder");
            if cycle == 0 {
                eprintln!(
                    "H.264 decoder: {} (hw={})",
                    dec.implementation(),
                    dec.hardware()
                );
            }
            enc.force_keyframe();
            for _ in 0..10 {
                let pkt = enc.encode_nv12(&nv12).expect("encode");
                dec.push(pkt.data, pkt.pts_ns).expect("push");
            }
            let first = rx
                .recv_timeout(Duration::from_secs(2))
                .expect("decoded at least one frame");
            let _ = crate::voice::Nv12Frame::from_decoded(first);
            drop(dec);
        }
        eprintln!("3x H.264 decoder open/decode/drop cycles succeeded");
    }

    #[test]
    #[ignore = "measures real 60fps-paced VA-API decode pipeline latency"]
    fn vaapi_pipeline_latency_benchmark() {
        use std::sync::mpsc;
        use std::time::{Duration, Instant};

        use super::{VideoDecoder, VideoEncoder};
        use crate::voice::share_settings::Encoder;

        gstreamer::init().unwrap();
        let (width, height, fps) = (1280u32, 720u32, 60u32);
        let y_len = (width * height) as usize;
        let uv_len = (width * height / 2) as usize;
        let mut nv12 = vec![180u8; y_len + uv_len];
        for pair in nv12[y_len..].as_chunks_mut::<2>().0 {
            pair[0] = 100;
            pair[1] = 160;
        }

        for (setting, codec) in [(Encoder::H264Gpu, Codec::H264), (Encoder::Av1, Codec::Av1)] {
            let Ok(enc) = VideoEncoder::new(setting, width, height, fps, 4_000_000) else {
                continue;
            };
            // Pre-encode 45 packets and strip any trailing/leading H.264 AUD NAL
            // (`00 00 00 01 09 xx`) to match real WebRTC RTP depacketized AUs.
            let mut packets = Vec::with_capacity(45);
            let mut had_aud = 0usize;
            for i in 0..45u64 {
                if i == 0 {
                    enc.force_keyframe();
                }
                let pkt = enc.encode_nv12(&nv12).expect("encode");
                let data = if codec == Codec::H264 {
                    let bytes = pkt.data.as_ref();
                    let stripped = strip_h264_aud(bytes);
                    if stripped.len() != bytes.len() {
                        had_aud += 1;
                    }
                    std::sync::Arc::<[u8]>::from(stripped)
                } else {
                    pkt.data
                };
                packets.push((data, pkt.pts_ns));
            }
            drop(enc);
            if codec == Codec::H264 {
                println!("H264 encoder packets with AUD NAL: {had_aud}/45");
            }

            let (tx, rx) = mpsc::channel();
            let mut dec = VideoDecoder::new(codec, move |frame| {
                let _ = tx.send((frame.decode_time, frame.dmabuf.is_some()));
            })
            .expect("open decoder");

            let period = Duration::from_micros(16_667);
            let mut times_ms = Vec::new();
            let mut dmabuf_count = 0usize;
            for (idx, (data, pts)) in packets.into_iter().enumerate() {
                let tick = Instant::now();
                dec.push(data, pts).expect("push");
                while let Ok((dt, is_dmabuf)) = rx.try_recv() {
                    if idx >= 5 {
                        times_ms.push(dt.as_secs_f64() * 1000.0);
                        dmabuf_count += usize::from(is_dmabuf);
                    }
                }
                let wait = period.saturating_sub(tick.elapsed());
                if !wait.is_zero() {
                    std::thread::sleep(wait);
                }
            }
            while let Ok((dt, is_dmabuf)) = rx.recv_timeout(Duration::from_millis(80)) {
                times_ms.push(dt.as_secs_f64() * 1000.0);
                dmabuf_count += usize::from(is_dmabuf);
            }
            times_ms.sort_by(f64::total_cmp);
            let n = times_ms.len().max(1);
            let avg = times_ms.iter().sum::<f64>() / n as f64;
            let p50 = times_ms[n / 2];
            let p95 = times_ms[(n * 95) / 100];
            let min = times_ms[0];
            let max = times_ms[n - 1];
            println!(
                "PIPELINE_BENCH {codec:?} ({}): n={n}, dmabuf={dmabuf_count}/{n}, avg={avg:.2}ms, p50={p50:.2}ms, p95={p95:.2}ms, min={min:.2}ms, max={max:.2}ms",
                dec.implementation()
            );
        }
    }

    fn strip_h264_aud(data: &[u8]) -> Vec<u8> {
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
}
