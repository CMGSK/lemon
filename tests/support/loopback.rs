//! Two in-process peer connections with a screen share flowing from one to
//! the other, connected to no server.

#![allow(dead_code)]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::StreamExt;
use livekit::webrtc::peer_connection_factory::native::PeerConnectionFactoryExt as _;
use livekit::webrtc::prelude::*;
use livekit::webrtc::stats::dictionaries::OutboundRtpStreamStats;
use livekit::webrtc::stats::{OutboundRtpStats, RtcStats};
use livekit::webrtc::video_source::native::NativeVideoSource;
use livekit::webrtc::video_stream::native::NativeVideoStream;
use tokio::sync::oneshot;

/// Two in-process peer connections, a synthetic screen share flowing from one
/// to the other.
pub struct Loopback {
    pub factory: PeerConnectionFactory,
    pub sender: PeerConnection,
    pub receiver: PeerConnection,
    pub transceiver: RtpTransceiver,
    stream: NativeVideoStream,
    capturing: Arc<AtomicBool>,
    capture: std::thread::JoinHandle<()>,
}

impl Loopback {
    /// A call whose sender captures `frame(index)` about 30 times a second.
    pub async fn connect(
        mime_type: &str,
        size: VideoResolution,
        mut frame: impl FnMut(u32) -> Box<dyn VideoBuffer> + Send + 'static,
    ) -> Self {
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

        let source = NativeVideoSource::new(size, true);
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
        let mut codecs: Vec<_> = factory
            .get_rtp_sender_capabilities(MediaType::Video)
            .codecs
            .into_iter()
            .filter(|codec| codec.mime_type.eq_ignore_ascii_case(mime_type))
            .collect();
        if mime_type.eq_ignore_ascii_case("video/H264") {
            transceiver
                .sender()
                .set_video_encoder_backend(VideoEncoderBackend::Hardware);
            codecs.sort_by_key(|codec| {
                !codec.sdp_fmtp_line.as_deref().is_some_and(|params| {
                    params.contains("profile-level-id=42e01f")
                        && params.contains("packetization-mode=1")
                })
            });
        }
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
                        buffer: frame(index),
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
        Self {
            factory,
            sender,
            receiver,
            transceiver,
            stream: NativeVideoStream::new(track),
            capturing,
            capture,
        }
    }

    pub async fn next_frame(&mut self) -> BoxVideoFrame {
        tokio::time::timeout(Duration::from_secs(10), self.stream.next())
            .await
            .expect("no decoded frame")
            .unwrap()
    }

    pub async fn outbound(&self) -> OutboundRtpStats {
        self.sender
            .get_stats()
            .await
            .unwrap()
            .into_iter()
            .find_map(|stats| match stats {
                RtcStats::OutboundRtp(rtp) if !rtp.outbound.encoder_implementation.is_empty() => {
                    Some(rtp)
                }
                _ => None,
            })
            .expect("no outbound video stats")
    }

    pub async fn encoder_stats(&self) -> OutboundRtpStreamStats {
        self.outbound().await.outbound
    }

    pub async fn sent_bytes(&self) -> u64 {
        self.outbound().await.sent.bytes_sent
    }

    pub fn close(self) {
        drop(self.stream);
        self.capturing.store(false, Ordering::Relaxed);
        self.capture.join().unwrap();
        self.sender.close();
        self.receiver.close();
        drop((self.transceiver, self.sender, self.receiver, self.factory));
    }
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
