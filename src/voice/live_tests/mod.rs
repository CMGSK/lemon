//! Runs a `VoiceConnection` against a local LiveKit server while a second
//! participant streams a test pattern as a screen share. Needs `livekit-server`
//! on `PATH` (the dev shell has it). Run them one at a time: shares in one
//! process share one upload limit (see `share_upload`) and one GPU.
//!
//! ```sh
//! cargo test -- --ignored --test-threads=1 voice::live_tests
//! ```

mod bench;
mod content;
pub(crate) mod metrics;

use std::net::{TcpListener, UdpSocket};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use futures::channel::mpsc::UnboundedReceiver;
use livekit::options::TrackPublishOptions;
use livekit::prelude::*;
use livekit::webrtc::prelude::{I420Buffer, VideoFrame, VideoRotation};
use livekit::webrtc::stats::{OutboundRtpStats, RtcStats};
use livekit::webrtc::video_source::native::NativeVideoSource;
use livekit::webrtc::video_source::{RtcVideoSource, VideoResolution};
use livekit_api::access_token::{AccessToken, VideoGrants};
use tokio::sync::watch;
use tokio::task::JoinHandle;

use super::connection::{Microphone, VoiceConnection, VoiceEvent};
use super::forward::Frame;
use super::screenshare::LiveStream;
use super::share::video_options;
use super::share_settings::{Encoder, ShareSettings};
use super::share_upload::ShareUpload;
use super::viewers::StreamViewer;
use crate::api::VoiceServer;
use crate::runtime::RUNTIME;
use crate::settings::AudioSettings;

const KEY: &str = "devkey";
const SECRET: &str = "devsecretdevsecretdevsecretdevsecret";
const ROOM: &str = "voice";
const STREAMER: &str = "user_1_streamer";

/// How long a stream may take to come back before the test gives up on it.
const RESUME: Duration = Duration::from_secs(15);

/// How often the streamer feeds a frame when its options set no frame rate.
const FEED_FPS: f64 = 60.0;

struct Server {
    process: Child,
    port: u16,
    config: String,
    url: String,
}

impl Server {
    fn start() -> Self {
        let port = free_tcp_port();
        let config = format!(
            "port: {port}\n\
             bind_addresses: [127.0.0.1]\n\
             rtc:\n  tcp_port: {tcp}\n  udp_port: {udp}\n  use_external_ip: false\n\
             keys:\n  {KEY}: {SECRET}\n\
             logging:\n  level: warn\n",
            tcp = free_tcp_port(),
            udp = free_udp_port(),
        );
        Self {
            process: spawn_server(port, &config),
            port,
            config,
            url: format!("ws://127.0.0.1:{port}"),
        }
    }

    /// Everyone's session is lost, so clients rejoin from scratch.
    fn restart(&mut self) {
        self.process.kill().ok();
        self.process.wait().ok();
        self.process = spawn_server(self.port, &self.config);
    }

    fn token(&self, identity: &str) -> String {
        AccessToken::with_api_key(KEY, SECRET)
            .with_identity(identity)
            .with_grants(VideoGrants {
                room_join: true,
                room: ROOM.to_owned(),
                ..Default::default()
            })
            .to_jwt()
            .unwrap()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.process.kill().ok();
        self.process.wait().ok();
    }
}

fn spawn_server(port: u16, config: &str) -> Child {
    let process = Command::new("livekit-server")
        .args(["--node-ip", "127.0.0.1", "--config-body", config])
        .stdout(Stdio::null())
        .spawn()
        .expect("livekit-server must be on PATH");
    let deadline = Instant::now() + Duration::from_secs(10);
    while std::net::TcpStream::connect(("127.0.0.1", port)).is_err() {
        assert!(Instant::now() < deadline, "livekit-server did not start");
        std::thread::sleep(Duration::from_millis(50));
    }
    process
}

fn free_tcp_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn free_udp_port() -> u16 {
    UdpSocket::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// A participant sharing a scrolling pattern at the frame rate it publishes.
struct Streamer {
    room: Room,
    source: NativeVideoSource,
    options: TrackPublishOptions,
    publication: Option<LocalTrackPublication>,
    /// Held while published, as the app holds it.
    upload: Option<ShareUpload>,
    _feed: JoinHandle<()>,
}

impl Streamer {
    async fn join(server: &Server) -> Self {
        let options = TrackPublishOptions {
            source: TrackSource::Screenshare,
            ..Default::default()
        };
        Self::join_with(
            server,
            VideoResolution {
                width: 320,
                height: 180,
            },
            options,
        )
        .await
    }

    async fn join_with(
        server: &Server,
        size: VideoResolution,
        options: TrackPublishOptions,
    ) -> Self {
        let mut offset = 0u8;
        let bands = move |size: &VideoResolution| {
            offset = offset.wrapping_add(4);
            pattern(size, offset)
        };
        Self::join_feeding(server, size, options, bands).await
    }

    /// Shares what `frames` draws, a frame each time it is called.
    async fn join_feeding(
        server: &Server,
        size: VideoResolution,
        options: TrackPublishOptions,
        mut frames: impl FnMut(&VideoResolution) -> I420Buffer + Send + 'static,
    ) -> Self {
        let (room, _events) =
            Room::connect(&server.url, &server.token(STREAMER), RoomOptions::default())
                .await
                .expect("streamer joins");
        let source = NativeVideoSource::new(size.clone(), true);
        let fps = options
            .video_encoding
            .as_ref()
            .map_or(FEED_FPS, |encoding| encoding.max_framerate);
        let feed = RUNTIME.spawn({
            let source = source.clone();
            async move {
                let mut ticks = tokio::time::interval(Duration::from_secs_f64(1.0 / fps));
                loop {
                    ticks.tick().await;
                    source.capture_frame(&VideoFrame::new(
                        VideoRotation::VideoRotation0,
                        frames(&size),
                    ));
                }
            }
        });
        let mut streamer = Self {
            room,
            source,
            options,
            publication: None,
            upload: None,
            _feed: feed,
        };
        streamer.publish().await;
        streamer
    }

    async fn publish(&mut self) {
        let track = LocalVideoTrack::create_video_track(
            "screen",
            RtcVideoSource::Native(self.source.clone()),
        );
        self.upload = self
            .options
            .video_encoding
            .as_ref()
            .map(|encoding| ShareUpload::reserve(encoding.max_bitrate));
        let publication = self
            .room
            .local_participant()
            .publish_track(LocalTrack::Video(track), self.options.clone())
            .await
            .expect("streamer publishes");
        self.publication = Some(publication);
    }

    /// What the encoder is doing, once it has sent anything.
    async fn outbound(&self) -> Option<OutboundRtpStats> {
        let publication = self.publication.as_ref().expect("published");
        let track = publication.track().expect("published");
        track
            .get_stats()
            .await
            .expect("stats")
            .into_iter()
            .find_map(|stats| match stats {
                RtcStats::OutboundRtp(rtp) => Some(rtp),
                _ => None,
            })
    }

    /// Waits for bandwidth estimation to let the encoder use `bitrate`. Until
    /// then webrtc drops frames to stay under the estimate.
    async fn ramped_up_to(&self, bitrate: f64) {
        tokio::time::timeout(Duration::from_secs(60), async {
            loop {
                let target = self.outbound().await.map(|rtp| rtp.outbound.target_bitrate);
                if target.is_some_and(|target| target >= bitrate) {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        })
        .await
        .expect("bandwidth estimation ramps up");
    }

    /// Asserts the encoder target stays at or under `cap` for a second while
    /// frames are encoded.
    async fn holds_under(&self, cap: f64) {
        for _ in 0..4 {
            let stats = self.outbound().await.expect("publishing");
            assert!(stats.outbound.target_bitrate <= cap, "{:?}", stats.outbound);
            assert!(stats.outbound.frames_encoded > 0);
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }

    async fn unpublish(&mut self) {
        let publication = self.publication.take().expect("published");
        self.room
            .local_participant()
            .unpublish_track(&publication.sid())
            .await
            .expect("streamer unpublishes");
        self.upload = None;
    }
}

/// Horizontal bands that move every frame, so each frame has to be encoded.
fn pattern(size: &VideoResolution, offset: u8) -> I420Buffer {
    let mut buffer = I420Buffer::new(size.width, size.height);
    let (stride, _, _) = buffer.strides();
    let (y, u, v) = buffer.data_mut();
    u.fill(128);
    v.fill(128);
    for (row, line) in y.chunks_mut(stride as usize).enumerate() {
        line.fill((row as u8).wrapping_add(offset));
    }
    buffer
}

struct Viewer {
    call: VoiceConnection,
    events: UnboundedReceiver<VoiceEvent>,
    frames: watch::Receiver<Option<Frame>>,
    /// The open view of the stream, without which its video pauses.
    viewing: Option<StreamViewer>,
}

impl Viewer {
    fn join(server: &Server) -> Self {
        let (call, events, frames) = VoiceConnection::connect(
            &VoiceServer {
                token: server.token("user_2_viewer"),
                endpoint: server.url.clone(),
                connection_id: "viewer".to_owned(),
                channel_id: None,
                e2ee_key: None,
            },
            Microphone::Off,
            AudioSettings::default(),
        );
        let viewing = Some(call.view_stream());
        Self {
            call,
            events,
            frames,
            viewing,
        }
    }

    /// Waits for the streamer's share to be listed and starts watching it.
    async fn watch_streamer(&mut self) -> LiveStream {
        let stream = tokio::time::timeout(RESUME, async {
            loop {
                match self.events.next().await.expect("call is running") {
                    VoiceEvent::StreamStarted(stream) => return stream,
                    VoiceEvent::Disconnected(reason) => panic!("disconnected: {reason}"),
                    _ => {}
                }
            }
        })
        .await
        .expect("the share is listed");
        self.call.watch(Some(stream.streamer.clone()));
        self.next_frame().await;
        stream
    }

    /// Waits for a frame newer than the last one seen.
    async fn next_frame(&mut self) {
        tokio::time::timeout(RESUME, async {
            loop {
                self.frames.changed().await.expect("call is running");
                if let Some(frame) = self.frames.borrow_and_update().as_ref() {
                    frame.request_next();
                    return;
                }
            }
        })
        .await
        .expect("frames arrive");
    }

    /// The frames shown per second, counted over `period`.
    async fn frame_rate(&mut self, period: Duration) -> f64 {
        let mut frames = 0u32;
        let counting = async {
            loop {
                self.frames.changed().await.expect("call is running");
                if let Some(frame) = self.frames.borrow_and_update().as_ref() {
                    frame.request_next();
                    frames += 1;
                }
            }
        };
        tokio::time::timeout(period, counting).await.ok();
        f64::from(frames) / period.as_secs_f64()
    }

    /// Runs `outage`, then waits for the watched video to drop out and come
    /// back. Fails if the stream is reported as ended on the way.
    async fn resumes_after(&mut self, outage: impl Future<Output = ()>) {
        let (frames, events) = (&mut self.frames, &mut self.events);
        let resumed = async {
            let mut dropped = false;
            loop {
                tokio::select! {
                    changed = frames.changed() => {
                        changed.expect("call is running");
                        let showing = frames.borrow_and_update().as_ref().map(Frame::request_next).is_some();
                        if !showing {
                            dropped = true;
                        } else if dropped {
                            return;
                        }
                    }
                    event = events.next() => match event.expect("call is running") {
                        VoiceEvent::StreamEnded(stream) => panic!("the stream ended ({stream})"),
                        VoiceEvent::Disconnected(reason) => panic!("disconnected: {reason}"),
                        _ => {}
                    },
                }
            }
        };
        let ((), resumed) = tokio::join!(outage, tokio::time::timeout(RESUME, resumed));
        resumed.expect("the stream comes back");
    }

    /// Waits for the stream to be reported as ended, returning how long that took.
    async fn ended_after(&mut self) -> Duration {
        let started = Instant::now();
        tokio::time::timeout(RESUME, async {
            loop {
                match self.events.next().await.expect("call is running") {
                    VoiceEvent::StreamEnded(_) => return started.elapsed(),
                    VoiceEvent::Disconnected(reason) => panic!("disconnected: {reason}"),
                    _ => {}
                }
            }
        })
        .await
        .expect("the stream ends")
    }
}

/// A permitted 1080p share at 60 fps: the GPU encodes it, and
/// the viewer shows every frame.
#[test]
#[ignore = "needs livekit-server and VA-API"]
fn a_1080p_share_is_encoded_on_the_gpu_at_full_frame_rate() {
    let server = Server::start();
    RUNTIME.block_on(async {
        let settings = ShareSettings::for_test_instance();
        let size = VideoResolution {
            width: 1920,
            height: 1080,
        };
        let options = video_options(settings, size.width, size.height);
        let streamer = Streamer::join_with(&server, size, options).await;
        let mut viewer = Viewer::join(&server);
        viewer.watch_streamer().await;
        streamer.ramped_up_to(8_000_000.0).await;

        let fps = viewer.frame_rate(Duration::from_secs(5)).await;
        let outbound = streamer.outbound().await.expect("encoding");
        let encoder = &outbound.outbound.encoder_implementation;
        assert!(encoder.contains("VAAPI"), "encoded by {encoder}");
        assert!(
            fps >= f64::from(settings.frame_rate.fps()) * 0.9,
            "{fps:.1} fps shown, outbound {:#?}",
            outbound.outbound
        );
    });
}

#[test]
#[ignore = "needs livekit-server"]
fn instance_video_ceiling_applies_in_place_and_survives_republication() {
    let server = Server::start();
    RUNTIME.block_on(async {
        let limits = |bitrate| crate::api::ShareLimits {
            bitrate,
            height: 1080,
            fps: 60,
        };
        let settings = ShareSettings::new(limits(3_000_000));
        let mut streamer = Streamer::join_with(
            &server,
            VideoResolution {
                width: 1920,
                height: 1080,
            },
            video_options(settings, 1920, 1080),
        )
        .await;
        let mut viewer = Viewer::join(&server);
        viewer.watch_streamer().await;
        streamer.ramped_up_to(2_700_000.0).await;
        streamer.holds_under(3_000_000.0).await;

        // A lower ceiling reaches the running track: same publication, and
        // the encoder keeps going.
        let published = streamer.publication.as_ref().expect("published").sid();
        let track = streamer.publication.as_ref().unwrap().track().unwrap();
        let encoded = streamer.outbound().await.unwrap().outbound.frames_encoded;
        assert!(webrtc_sys::set_sender_max_bitrate(
            &track.rtc_track().id(),
            Some(1_500_000)
        ));
        tokio::time::timeout(Duration::from_secs(5), async {
            while streamer.outbound().await.unwrap().outbound.target_bitrate > 1_500_000.0 {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .expect("the lower ceiling applies in place");
        streamer.holds_under(1_500_000.0).await;
        assert_eq!(streamer.publication.as_ref().unwrap().sid(), published);
        assert!(streamer.outbound().await.unwrap().outbound.frames_encoded > encoded + 30);

        // Republishing, as a resolution change does, keeps the ceiling.
        streamer.unpublish().await;
        streamer.options = video_options(settings.with_limits(limits(1_500_000)), 1920, 1080);
        streamer.publish().await;
        streamer.ramped_up_to(1_350_000.0).await;
        streamer.holds_under(1_500_000.0).await;
    });
}

/// A scrolling page encodes small, and the bandwidth estimate only grows with
/// what is sent, so unless the share's bitrate is reserved it sinks to a few
/// Mbps and AV1 is stuck there, blurry, even when the screen gets busy.
#[test]
#[ignore = "needs livekit-server and VA-API"]
fn a_calm_av1_share_keeps_its_full_bitrate_ready() {
    let server = Server::start();
    RUNTIME.block_on(async {
        let settings = ShareSettings {
            encoder: Encoder::Av1,
            ..ShareSettings::for_test_instance()
        };
        let size = VideoResolution {
            width: 2560,
            height: 1440,
        };
        let bitrate = settings.bitrate(size.width, size.height) as f64;
        let options = video_options(settings, size.width, size.height);
        let mut page = content::ScrollingPage::new(&size);
        let streamer =
            Streamer::join_feeding(&server, size, options, move |_| page.next_frame()).await;
        let mut viewer = Viewer::join(&server);
        viewer.watch_streamer().await;
        // WebRTC rounds the target to whole kbps.
        let full = bitrate * 0.95;
        streamer.ramped_up_to(full).await;

        // Long enough for an estimate held up by nothing to sink again.
        tokio::time::sleep(Duration::from_secs(10)).await;
        let outbound = streamer.outbound().await.expect("encoding");
        assert!(
            outbound.outbound.target_bitrate >= full,
            "{:.1} Mbps allowed of {:.1}",
            outbound.outbound.target_bitrate / 1e6,
            bitrate / 1e6
        );
    });
}

#[test]
#[ignore = "needs livekit-server"]
fn conversion_waits_for_the_view_to_request_another_frame() {
    let server = Server::start();
    RUNTIME.block_on(async {
        let _streamer = Streamer::join(&server).await;
        let mut viewer = Viewer::join(&server);
        viewer.watch_streamer().await;
        viewer.frames.changed().await.expect("call is running");
        let frame = viewer
            .frames
            .borrow_and_update()
            .clone()
            .expect("video playing");
        assert!(
            tokio::time::timeout(Duration::from_millis(300), viewer.frames.changed())
                .await
                .is_err()
        );
        frame.request_next();
        viewer.next_frame().await;
    });
}

#[test]
#[ignore = "needs livekit-server"]
fn the_video_pauses_while_no_view_shows_it() {
    let server = Server::start();
    RUNTIME.block_on(async {
        let _streamer = Streamer::join(&server).await;
        let mut viewer = Viewer::join(&server);
        viewer.watch_streamer().await;

        viewer.viewing = None;
        // Frames already on their way still arrive.
        viewer.frame_rate(Duration::from_secs(1)).await;
        let paused = viewer.frame_rate(Duration::from_secs(1)).await;
        assert_eq!(paused, 0.0, "{paused:.1} fps while hidden");

        viewer.viewing = Some(viewer.call.view_stream());
        viewer.next_frame().await;
    });
}

/// Every encoder the share settings offer sends a stream the viewer shows,
/// encoded where the setting says.
#[test]
#[ignore = "needs livekit-server and VA-API"]
fn every_encoder_sends_a_stream_the_viewer_shows() {
    RUNTIME.block_on(async {
        for encoder in Encoder::ALL {
            let server = Server::start();
            let settings = ShareSettings {
                encoder,
                ..ShareSettings::for_test_instance()
            };
            let size = VideoResolution {
                width: 1280,
                height: 720,
            };
            let options = video_options(settings, size.width, size.height);
            let streamer = Streamer::join_with(&server, size, options).await;
            let mut viewer = Viewer::join(&server);
            viewer.watch_streamer().await;

            let fps = viewer.frame_rate(Duration::from_secs(3)).await;
            let outbound = streamer.outbound().await.expect("encoding");
            let used = outbound.outbound.encoder_implementation;
            let gpu = |codec| webrtc_sys::vaapi_encoder::encodes_on_gpu(codec);
            let expected = match encoder {
                Encoder::H264Gpu => "VAAPI",
                Encoder::H264Cpu => "OpenH264",
                Encoder::Vp9 if gpu("VP9") => "VAAPI",
                Encoder::Vp9 => "libvpx",
                Encoder::Av1 if gpu("AV1") => "VAAPI",
                Encoder::Av1 => "libaom",
            };
            assert!(used.contains(expected), "{encoder:?} encoded by {used}");
            assert!(fps > 0.0, "{encoder:?} never shown");
            eprintln!("{encoder:?}: {used} at {fps:.1} fps");
        }
    });
}

/// A streamer republishes after a codec change, which gives the share a new
/// track.
#[test]
#[ignore = "needs livekit-server"]
fn watching_resumes_after_the_streamer_republishes() {
    let server = Server::start();
    RUNTIME.block_on(async {
        let mut streamer = Streamer::join(&server).await;
        let mut viewer = Viewer::join(&server);
        viewer.watch_streamer().await;

        viewer
            .resumes_after(async {
                streamer.unpublish().await;
                streamer.publish().await;
            })
            .await;
    });
}

/// Both connections fail to resume and rejoin: the room forgets everyone, and
/// the streamer republishes under a new track.
#[test]
#[ignore = "needs livekit-server"]
fn watching_resumes_after_the_server_restarts() {
    let mut server = Server::start();
    RUNTIME.block_on(async {
        let _streamer = Streamer::join(&server).await;
        let mut viewer = Viewer::join(&server);
        viewer.watch_streamer().await;

        viewer.resumes_after(async { server.restart() }).await;
    });
}

/// A share that stops for good still ends, once it has had time to come back.
#[test]
#[ignore = "needs livekit-server"]
fn a_stopped_stream_ends_after_waiting_for_it() {
    let server = Server::start();
    RUNTIME.block_on(async {
        let mut streamer = Streamer::join(&server).await;
        let mut viewer = Viewer::join(&server);
        viewer.watch_streamer().await;

        streamer.unpublish().await;

        let waited = viewer.ended_after().await;
        assert!(
            waited >= Duration::from_secs(3),
            "ended after {waited:?}, before the stream had time to come back"
        );
        assert!(viewer.frames.borrow().is_none());
    });
}
