//! Runs Lemon's pure-Rust `VoiceConnection` against a local `livekit-server`
//! while a second pure-Rust participant streams a screen share.
//!
//! ```sh
//! cargo test -- --ignored --test-threads=1 voice::live_tests
//! ```

mod bench;
mod content;
mod metrics;

use std::net::{TcpListener, UdpSocket};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use futures::StreamExt as _;
use futures::channel::mpsc::UnboundedReceiver;
use ring::hmac;
use str0m::media::{Frequency, MediaTime};
use tokio::sync::watch;

use super::connection::{Microphone, VoiceConnection, VoiceEvent};
use super::forward::Frame;
use super::rtc::room::{LiveKitRoom, PublishedTrack, RoomEvent};
use super::screenshare::LiveStream;
use super::types::TrackSource;
use super::viewers::StreamViewer;
use crate::voice::AudioSettings;
use fluxer_client::VoiceServer;
use fluxer_model::ShareLimits;
use lemon_video::{Encoder, ShareSettings, StreamQuality, VideoEncoder, VideoResolution};

/// The live tests drive real calls the way the app does, on a shared runtime.
static RUNTIME: std::sync::LazyLock<tokio::runtime::Runtime> = std::sync::LazyLock::new(|| {
    tokio::runtime::Runtime::new().expect("failed to start the tokio runtime")
});

/// Settings a server with no limits would accept, for the full benchmark matrix.
fn unlimited_share_settings() -> ShareSettings {
    ShareSettings::new(
        StreamQuality::default(),
        ShareLimits {
            bitrate: 50_000_000,
            height: 2160,
            fps: 120,
        },
    )
}

const KEY: &str = "devkey";
const SECRET: &str = "devsecretdevsecretdevsecretdevsecret";
const ROOM: &str = "voice";
const STREAMER: &str = "user_1_streamer";
const RESUME: Duration = Duration::from_secs(15);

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

    fn restart(&mut self) {
        self.process.kill().ok();
        self.process.wait().ok();
        self.process = spawn_server(self.port, &self.config);
    }

    fn token(&self, identity: &str) -> String {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"HS256","typ":"JWT"}"#);
        let claims = serde_json::json!({
            "iss": KEY,
            "sub": identity,
            "nbf": now.saturating_sub(10),
            "exp": now + 3600,
            "video": { "roomJoin": true, "room": ROOM },
        });
        let payload = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&claims).unwrap());
        let signing_input = format!("{header}.{payload}");
        let key = hmac::Key::new(hmac::HMAC_SHA256, SECRET.as_bytes());
        let sig = URL_SAFE_NO_PAD.encode(hmac::sign(&key, signing_input.as_bytes()));
        format!("{signing_input}.{sig}")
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

#[derive(Default)]
struct StreamerCounters {
    frames_encoded: AtomicU64,
    bytes_sent: AtomicU64,
    encode_time_ns: AtomicU64,
    key_frames: AtomicU64,
    plis: AtomicU64,
}

struct Streamer {
    room: LiveKitRoom,
    size: VideoResolution,
    settings: ShareSettings,
    track: Option<PublishedTrack>,
    target_bitrate: Arc<AtomicU64>,
    force_keyframe: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    counters: Arc<StreamerCounters>,
    implementation: Arc<std::sync::Mutex<String>>,
    _events: tokio::task::JoinHandle<()>,
}

impl Streamer {
    async fn join(server: &Server) -> Self {
        Self::join_with(
            server,
            VideoResolution {
                width: 320,
                height: 180,
            },
            unlimited_share_settings(),
        )
        .await
    }

    async fn join_with(server: &Server, size: VideoResolution, settings: ShareSettings) -> Self {
        let mut page = content::ScrollingPage::new(size.width, size.height);
        Self::join_feeding(server, size, settings, move |_| page.next_frame()).await
    }

    async fn join_feeding(
        server: &Server,
        size: VideoResolution,
        settings: ShareSettings,
        mut frames: impl FnMut(&VideoResolution) -> Vec<u8> + Send + 'static,
    ) -> Self {
        let (room, mut room_events) =
            LiveKitRoom::connect(&server.url, &server.token(STREAMER), false, None)
                .await
                .expect("streamer joins");

        let bitrate = settings.bitrate(size.width, size.height);
        let target_bitrate = Arc::new(AtomicU64::new(bitrate));
        let force_keyframe = Arc::new(AtomicBool::new(true));
        let stop = Arc::new(AtomicBool::new(false));
        let counters = Arc::new(StreamerCounters::default());
        let implementation = Arc::new(std::sync::Mutex::new(String::new()));

        let kf_evt = force_keyframe.clone();
        let cnt_evt = counters.clone();
        let events_task = RUNTIME.spawn(async move {
            while let Some(ev) = room_events.recv().await {
                if let RoomEvent::KeyframeRequested(_) = ev {
                    cnt_evt.plis.fetch_add(1, Ordering::Relaxed);
                    kf_evt.store(true, Ordering::Relaxed);
                }
            }
        });

        let mut streamer = Self {
            room,
            size,
            settings,
            track: None,
            target_bitrate,
            force_keyframe,
            stop,
            counters,
            implementation,
            _events: events_task,
        };
        streamer.publish_with(move |s| frames(s)).await;
        streamer
    }

    async fn publish_with(
        &mut self,
        mut frames: impl FnMut(&VideoResolution) -> Vec<u8> + Send + 'static,
    ) {
        let bitrate = self.settings.bitrate(self.size.width, self.size.height);
        let fps = self.settings.frame_rate.fps();
        let track = self
            .room
            .publish_video_track(
                "screen",
                TrackSource::Screenshare,
                self.settings.encoder.codec(),
                self.size,
                bitrate as u32,
                "screen_share",
            )
            .await
            .expect("streamer publishes");
        self.room.set_publisher_bwe(0, bitrate + 1_000_000);
        self.target_bitrate.store(bitrate, Ordering::Relaxed);
        self.stop.store(false, Ordering::Relaxed);

        let stop = self.stop.clone();
        let target_br = self.target_bitrate.clone();
        let force_kf = self.force_keyframe.clone();
        let counters = self.counters.clone();
        let impl_name = self.implementation.clone();
        let room = self.room.clone();
        let pub_track = track;
        let transmission = tokio_util::sync::CancellationToken::new();
        let size = self.size;
        let encoder_setting = self.settings.encoder;

        std::thread::Builder::new()
            .name("test-streamer".into())
            .spawn(move || {
                let encoder =
                    VideoEncoder::new(encoder_setting, size.width, size.height, fps, bitrate)
                        .expect("video encoder");
                *impl_name.lock().unwrap() = encoder.implementation().to_owned();
                let mut applied_br = bitrate;
                let interval = Duration::from_secs_f64(1.0 / f64::from(fps));
                let start = Instant::now();
                let mut i = 0u64;
                while !stop.load(Ordering::Relaxed) {
                    let target = start + interval.mul_f64(i as f64);
                    if let Some(wait) = target.checked_duration_since(Instant::now()) {
                        std::thread::sleep(wait);
                    }
                    let want_br = target_br.load(Ordering::Relaxed);
                    if want_br != applied_br {
                        encoder.set_bitrate(want_br);
                        applied_br = want_br;
                    }
                    if force_kf.swap(false, Ordering::Relaxed) || room.video_needs_sync() {
                        encoder.force_keyframe();
                    }
                    let nv12 = frames(&size);
                    if let Ok(pkt) = encoder.encode_nv12(&nv12) {
                        counters.frames_encoded.fetch_add(1, Ordering::Relaxed);
                        counters
                            .bytes_sent
                            .fetch_add(pkt.data.len() as u64, Ordering::Relaxed);
                        counters
                            .encode_time_ns
                            .fetch_add(pkt.encode_time.as_nanos() as u64, Ordering::Relaxed);
                        if pkt.is_keyframe {
                            counters.key_frames.fetch_add(1, Ordering::Relaxed);
                        }
                        let rtp_ts = ((u128::from(pkt.pts_ns) * 90_000) / 1_000_000_000) as u64;
                        room.write_frame(
                            &pub_track,
                            MediaTime::new(rtp_ts, Frequency::NINETY_KHZ),
                            pkt.data,
                            crate::voice::lifecycle::Transmission::Video(
                                transmission.clone(),
                                pkt.is_keyframe,
                            ),
                        );
                    }
                    i += 1;
                }
            })
            .expect("spawn streamer");

        self.track = Some(track);
    }

    async fn unpublish(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(track) = self.track.take() {
            self.room.unpublish_track(track).await.ok();
        }
    }
}

impl Drop for Streamer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self._events.abort();
    }
}

struct Viewer {
    call: VoiceConnection,
    events: UnboundedReceiver<VoiceEvent>,
    frames: watch::Receiver<Option<Frame>>,
    viewing: Option<StreamViewer>,
}

impl Viewer {
    fn join(server: &Server) -> Self {
        Self::join_as(server, "user_2_viewer", None)
    }

    fn join_as(server: &Server, identity: &str, e2ee_key: Option<String>) -> Self {
        let (call, events, frames) = VoiceConnection::connect(
            RUNTIME.handle(),
            &VoiceServer {
                token: server.token(identity),
                endpoint: server.url.clone(),
                connection_id: identity.to_owned(),
                channel_id: None,
                e2ee_key,
            },
            Microphone::Off,
            AudioSettings::default(),
            false,
            false,
        );
        let viewing = Some(call.view_stream());
        Self {
            call,
            events,
            frames,
            viewing,
        }
    }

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

    async fn next_frame(&mut self) {
        tokio::time::timeout(RESUME, async {
            loop {
                self.frames.changed().await.expect("call is running");
                let frame = self.frames.borrow_and_update().clone();
                if let Some(frame) = frame {
                    frame.request_next();
                    return;
                }
            }
        })
        .await
        .expect("frames arrive");
    }

    async fn frame_rate(&mut self, period: Duration) -> f64 {
        let mut frames = 0u32;
        let counting = async {
            loop {
                self.frames.changed().await.expect("call is running");
                let frame = self.frames.borrow_and_update().clone();
                if let Some(frame) = frame {
                    if let Some(dmabuf) = frame.planes.dmabuf() {
                        assert!(
                            dmabuf.wait_readable(Duration::ZERO),
                            "decoder still writing a delivered frame"
                        );
                    }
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
                        let frame = frames.borrow_and_update().clone();
                        let showing = frame.as_ref().map(Frame::request_next).is_some();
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

#[test]
#[ignore = "needs livekit-server and VA-API"]
fn a_1080p_share_is_encoded_on_the_gpu_at_full_frame_rate() {
    let server = Server::start();
    RUNTIME.block_on(async {
        let settings = unlimited_share_settings();
        let size = VideoResolution {
            width: 1920,
            height: 1080,
        };
        let streamer = Streamer::join_with(&server, size, settings).await;
        let mut viewer = Viewer::join(&server);
        viewer.watch_streamer().await;

        let fps = viewer.frame_rate(Duration::from_secs(4)).await;
        let encoder = streamer.implementation.lock().unwrap().clone();
        assert!(encoder.contains("VAAPI"), "encoded by {encoder}");
        assert!(
            fps >= f64::from(settings.frame_rate.fps()) * 0.9,
            "{fps:.1} fps shown"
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
        viewer.frame_rate(Duration::from_secs(1)).await;
        let paused = viewer.frame_rate(Duration::from_secs(1)).await;
        assert_eq!(paused, 0.0, "{paused:.1} fps while hidden");

        viewer.viewing = Some(viewer.call.view_stream());
        viewer.next_frame().await;
    });
}

#[test]
#[ignore = "needs livekit-server and VA-API"]
fn every_encoder_sends_a_stream_the_viewer_shows() {
    RUNTIME.block_on(async {
        for encoder in Encoder::ALL {
            let server = Server::start();
            let settings = ShareSettings {
                encoder,
                ..unlimited_share_settings()
            };
            let size = VideoResolution {
                width: 1280,
                height: 720,
            };
            let streamer = Streamer::join_with(&server, size, settings).await;
            let mut viewer = Viewer::join(&server);
            viewer.watch_streamer().await;

            let fps = viewer.frame_rate(Duration::from_secs(3)).await;
            let used = streamer.implementation.lock().unwrap().clone();
            assert!(fps > 0.0, "{encoder:?} ({used}) never shown");
            eprintln!("{encoder:?}: {used} at {fps:.1} fps");
        }
    });
}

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

#[test]
#[ignore = "needs livekit-server"]
fn a_participant_never_receives_its_own_tracks() {
    let server = Server::start();
    RUNTIME.block_on(async {
        let (room, mut events) =
            LiveKitRoom::connect(&server.url, &server.token(STREAMER), false, None)
                .await
                .expect("joins");
        room.publish_audio_track(
            "microphone",
            TrackSource::Microphone,
            true,
            "microphone",
            false,
        )
        .await
        .expect("publishes");

        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        while let Ok(Some(event)) = tokio::time::timeout_at(deadline, events.recv()).await {
            if let RoomEvent::TrackPublished { participant, .. } = event {
                panic!("own track announced as {}'s", participant.identity.0);
            }
        }
        assert!(room.remote_participants().await.is_empty());
    });
}

/// The SFU reuses the transceiver of a resubscribed track.
#[test]
#[ignore = "needs livekit-server"]
fn a_stream_shows_again_after_watching_it_again() {
    let server = Server::start();
    RUNTIME.block_on(async {
        let _streamer = Streamer::join(&server).await;
        let mut viewer = Viewer::join(&server);
        let stream = viewer.watch_streamer().await;

        viewer.call.watch(None);
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert!(viewer.frames.borrow().is_none());

        let started = Instant::now();
        viewer.call.watch(Some(stream.streamer));
        viewer.next_frame().await;
        let waited = started.elapsed();
        assert!(
            waited < Duration::from_secs(3),
            "first frame after {waited:?}"
        );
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

/// Repeatedly starting and stopping a share reuses subscriber transceivers with
/// new track SIDs, SSRCs, and codecs, and must keep working for both existing and new viewers.
#[test]
#[ignore = "needs livekit-server"]
fn a_stream_remains_viewable_after_repeated_restarts() {
    let server = Server::start();
    RUNTIME.block_on(async {
        let mut streamer = Streamer::join(&server).await;
        let mut viewer = Viewer::join(&server);
        let codecs = [
            Encoder::H264Gpu,
            Encoder::Av1,
            Encoder::H264Gpu,
            Encoder::Vp9,
        ];

        for (round, encoder) in codecs.into_iter().enumerate() {
            if round > 0 {
                streamer.settings.encoder = encoder;
                let mut page =
                    content::ScrollingPage::new(streamer.size.width, streamer.size.height);
                streamer.publish_with(move |_| page.next_frame()).await;
            }
            let _stream = viewer.watch_streamer().await;
            let fps = viewer.frame_rate(Duration::from_secs(1)).await;
            assert!(fps > 0.0, "round {round} ({encoder:?}): no frames shown");

            // Also verify a brand-new viewer can still see the streamer after restarts.
            if round == codecs.len() - 1 {
                let mut late_viewer = Viewer::join_as(&server, "user_3_viewer", None);
                late_viewer.watch_streamer().await;
                let late_fps = late_viewer.frame_rate(Duration::from_secs(1)).await;
                assert!(late_fps > 0.0, "late viewer saw no frames on round {round}");
            }

            streamer.unpublish().await;
            if round % 2 == 0 {
                // Viewer sees StreamEnded and drops watch before next start.
                let _ = viewer.ended_after().await;
                viewer.call.watch(None);
            } else {
                // Viewer explicitly stops watching before next start.
                viewer.call.watch(None);
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        }
    });
}
