//! Sends a synthetic screen share between two in-process peer connections and
//! checks that the receiver decodes it on the GPU with VA-API. Connects to no
//! server. Needs a VA-API capable GPU, so it is ignored by default:
//!
//!     cargo test --test vaapi_loopback -- --ignored --nocapture

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::StreamExt;
use livekit::webrtc::peer_connection_factory::native::PeerConnectionFactoryExt as _;
use livekit::webrtc::prelude::*;
use livekit::webrtc::stats::RtcStats;
use livekit::webrtc::video_source::native::NativeVideoSource;
use livekit::webrtc::video_stream::native::NativeVideoStream;
use tokio::sync::oneshot;

#[allow(dead_code)]
#[path = "../src/voice/stats.rs"]
mod stats;

const WIDTH: u32 = 1280;
const HEIGHT: u32 = 720;
const FRAMES: usize = 60;

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a VA-API capable GPU"]
async fn h264_is_decoded_on_the_gpu() {
    loopback("video/H264").await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a VA-API capable GPU"]
async fn vp9_is_decoded_on_the_gpu() {
    loopback("video/VP9").await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a VA-API capable GPU"]
async fn av1_is_decoded_on_the_gpu() {
    loopback("video/AV1").await;
}

async fn loopback(mime_type: &str) {
    let factory = PeerConnectionFactory::default();
    let config = || {
        let mut config = RtcConfiguration::default();
        config.continual_gathering_policy = ContinualGatheringPolicy::GatherOnce;
        config
    };
    let sender = factory.create_peer_connection(config()).unwrap();
    let receiver = factory.create_peer_connection(config()).unwrap();

    let (track_tx, track_rx) = oneshot::channel();
    let track_tx = Mutex::new(Some(track_tx));
    receiver.on_track(Some(Box::new(move |event| {
        if let MediaStreamTrack::Video(track) = event.track
            && let Some(tx) = track_tx.lock().unwrap().take()
        {
            let _ = tx.send(track);
        }
    })));

    let source = NativeVideoSource::new(
        VideoResolution {
            width: WIDTH,
            height: HEIGHT,
        },
        true,
    );
    let track = factory.create_video_track("screen", source.clone());
    let transceiver = sender
        .add_transceiver(
            MediaStreamTrack::Video(track),
            RtpTransceiverInit {
                direction: RtpTransceiverDirection::SendOnly,
                stream_ids: vec!["screen".into()],
                send_encodings: vec![RtpEncodingParameters::default()],
            },
        )
        .unwrap();
    let codecs: Vec<_> = factory
        .get_rtp_sender_capabilities(MediaType::Video)
        .codecs
        .into_iter()
        .filter(|codec| codec.mime_type.eq_ignore_ascii_case(mime_type))
        .collect();
    assert!(!codecs.is_empty(), "libwebrtc cannot encode {mime_type}");
    transceiver.set_codec_preferences(codecs).unwrap();

    let offer = sender.create_offer(OfferOptions::default()).await.unwrap();
    let offer = set_local_with_candidates(&sender, offer).await;
    receiver.set_remote_description(offer).await.unwrap();
    let answer = receiver
        .create_answer(AnswerOptions::default())
        .await
        .unwrap();
    let answer = set_local_with_candidates(&receiver, answer).await;
    sender.set_remote_description(answer).await.unwrap();

    let capturing = Arc::new(AtomicBool::new(true));
    let capture = std::thread::spawn({
        let capturing = capturing.clone();
        move || {
            let mut index = 0u32;
            while capturing.load(Ordering::Relaxed) {
                source.capture_frame(&VideoFrame {
                    rotation: VideoRotation::VideoRotation0,
                    timestamp_us: 0,
                    frame_metadata: None,
                    buffer: test_pattern(index),
                });
                index += 1;
                std::thread::sleep(Duration::from_millis(33));
            }
        }
    });

    let track = tokio::time::timeout(Duration::from_secs(10), track_rx)
        .await
        .expect("no remote track")
        .unwrap();
    let mut stream = NativeVideoStream::new(track);
    let mut nv12_frames = 0;
    for _ in 0..FRAMES {
        let frame = tokio::time::timeout(Duration::from_secs(10), stream.next())
            .await
            .expect("no decoded frame")
            .unwrap();
        let buffer = frame.buffer.as_ref();
        assert!(buffer.width() <= WIDTH && buffer.height() <= HEIGHT);
        // VA-API outputs NV12; libwebrtc's software decoders output I420.
        if buffer.buffer_type() == VideoBufferType::NV12 {
            nv12_frames += 1;
        }
    }

    let stats = receiver.get_stats().await.unwrap();
    let decoder = stats
        .iter()
        .find_map(|stats| match stats {
            RtcStats::InboundRtp(rtp) if !rtp.inbound.decoder_implementation.is_empty() => {
                Some(&rtp.inbound)
            }
            _ => None,
        })
        .expect("no inbound video stats");
    eprintln!(
        "{mime_type}: {FRAMES} frames, {nv12_frames} NV12, decoder {:?}, \
         power efficient {}, {} frames decoded",
        decoder.decoder_implementation, decoder.power_efficient_decoder, decoder.frames_decoded,
    );
    let decoder = decoder.clone();

    // Two polls a second apart, as the call task does, with frames drained in
    // between so the decoder keeps going. The call polls one track, so the
    // polls read the report filtered to its receiver.
    let local = |frames| stats::LocalCounters {
        frames,
        convert_time: Duration::from_millis(frames),
    };
    let mut drained = FRAMES as u64;
    let track_receiver = receiver.receivers().into_iter().next().unwrap();
    let before = track_receiver.get_stats().await.unwrap();
    let before = stats::Snapshot::parse(&before, None, local(drained));
    let started = std::time::Instant::now();
    while started.elapsed() < Duration::from_secs(1) {
        tokio::time::timeout(Duration::from_secs(10), stream.next())
            .await
            .expect("no decoded frame")
            .unwrap();
        drained += 1;
    }
    let after = track_receiver.get_stats().await.unwrap();
    let elapsed = started.elapsed().as_secs_f64();
    let after = stats::Snapshot::parse(&after, None, local(drained));
    let sid = livekit::prelude::TrackSid::try_from("TR_loopback".to_owned()).unwrap();
    let derived = stats::derive(sid, Some(&before), &after, elapsed);
    eprintln!("{derived:#?}");

    drop(stream);
    capturing.store(false, Ordering::Relaxed);
    capture.join().unwrap();
    sender.close();
    receiver.close();

    assert_eq!(decoder.decoder_implementation, "VA-API (FFmpeg)");
    assert!(decoder.power_efficient_decoder);
    assert_eq!(nv12_frames, FRAMES);

    let video = derived.video.expect("no video stats");
    let codec = video.codec.expect("no codec");
    let name = mime_type.strip_prefix("video/").unwrap();
    assert!(codec.starts_with(name), "{codec} is not {name}");
    assert_eq!(video.decoder.as_deref(), Some("VA-API (FFmpeg)"));
    assert_eq!(video.hardware, Some(true));
    let (width, height) = video.resolution.expect("no resolution");
    assert!(width <= WIDTH && height <= HEIGHT && width > 0 && height > 0);
    for (name, rate) in [
        ("decoded fps", video.decoded_fps),
        ("received fps", video.received_fps),
        ("output fps", video.output_fps),
        ("bitrate", video.bitrate),
        ("decode time", video.decode_ms),
        ("convert time", video.convert_ms),
    ] {
        assert!(rate.is_some_and(|rate| rate > 0.0), "{name} is {rate:?}");
    }
    assert!(video.key_frames > 0);
    let connection = derived.connection.expect("no connection stats");
    assert!(connection.local_candidate.is_some());
    assert!(connection.remote_candidate.is_some());
    assert!(!connection.relayed);
}

/// Sets `description` as `pc`'s local description and returns it with all of
/// `pc`'s ICE candidates in it, so the peers need no trickle ICE: webrtc-sys'
/// add_ice_candidate reads freed stack memory when libwebrtc completes it
/// asynchronously, as it does before the remote description is set.
async fn set_local_with_candidates(
    pc: &PeerConnection,
    description: SessionDescription,
) -> SessionDescription {
    let candidates = Arc::new(Mutex::new(String::new()));
    let (gathered_tx, gathered_rx) = oneshot::channel();
    let gathered_tx = Mutex::new(Some(gathered_tx));
    pc.on_ice_candidate(Some(Box::new({
        let candidates = candidates.clone();
        move |candidate| {
            let line = format!("a={}\r\n", candidate.to_string());
            candidates.lock().unwrap().push_str(&line);
        }
    })));
    pc.on_ice_gathering_state_change(Some(Box::new(move |state| {
        if state == IceGatheringState::Complete
            && let Some(tx) = gathered_tx.lock().unwrap().take()
        {
            let _ = tx.send(());
        }
    })));

    let sdp_type = description.sdp_type();
    let sdp = description.to_string();
    pc.set_local_description(description).await.unwrap();
    tokio::time::timeout(Duration::from_secs(10), gathered_rx)
        .await
        .expect("ICE gathering did not complete")
        .unwrap();
    pc.on_ice_candidate(None);
    pc.on_ice_gathering_state_change(None);

    // One m= section, so the candidates can go at the end.
    let sdp = sdp + candidates.lock().unwrap().as_str();
    SessionDescription::parse(&sdp, sdp_type).unwrap()
}

/// A frame of moving gradients, so the encoder has real motion to encode.
fn test_pattern(index: u32) -> I420Buffer {
    let mut buffer = I420Buffer::new(WIDTH, HEIGHT);
    let (stride_y, stride_u, stride_v) = buffer.strides();
    let (y, u, v) = buffer.data_mut();
    for row in 0..HEIGHT {
        for col in 0..WIDTH {
            y[(row * stride_y + col) as usize] = (col + row + index * 4) as u8;
        }
    }
    for row in 0..HEIGHT / 2 {
        for col in 0..WIDTH / 2 {
            u[(row * stride_u + col) as usize] = (col + index) as u8;
            v[(row * stride_v + col) as usize] = (row + index * 2) as u8;
        }
    }
    buffer
}
