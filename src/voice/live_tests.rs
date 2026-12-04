//! Runs a `VoiceConnection` against a local LiveKit server while a second
//! participant streams a test pattern as a screen share. Needs `livekit-server`
//! on `PATH` (the dev shell has it):
//!
//! ```sh
//! cargo test -- --ignored voice::live_tests
//! ```

use std::net::{TcpListener, UdpSocket};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use futures::channel::mpsc::UnboundedReceiver;
use livekit::options::TrackPublishOptions;
use livekit::prelude::*;
use livekit::webrtc::prelude::{I420Buffer, VideoFrame, VideoRotation};
use livekit::webrtc::video_source::native::NativeVideoSource;
use livekit::webrtc::video_source::{RtcVideoSource, VideoResolution};
use livekit_api::access_token::{AccessToken, VideoGrants};
use tokio::sync::watch;
use tokio::task::JoinHandle;

use super::connection::{Microphone, VoiceConnection, VoiceEvent};
use super::forward::Frame;
use super::screenshare::LiveStream;
use crate::api::VoiceServer;
use crate::runtime::RUNTIME;

const KEY: &str = "devkey";
const SECRET: &str = "devsecretdevsecretdevsecretdevsecret";
const ROOM: &str = "voice";
const STREAMER: &str = "user_1_streamer";

/// How long a stream may take to come back before the test gives up on it.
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

/// A participant sharing a solid frame at 30 fps.
struct Streamer {
    room: Room,
    source: NativeVideoSource,
    publication: Option<LocalTrackPublication>,
    _feed: JoinHandle<()>,
}

impl Streamer {
    async fn join(server: &Server) -> Self {
        let (room, _events) =
            Room::connect(&server.url, &server.token(STREAMER), RoomOptions::default())
                .await
                .expect("streamer joins");
        let source = NativeVideoSource::new(
            VideoResolution {
                width: 320,
                height: 180,
            },
            true,
        );
        let feed = RUNTIME.spawn({
            let source = source.clone();
            async move {
                let mut ticks = tokio::time::interval(Duration::from_millis(33));
                loop {
                    ticks.tick().await;
                    source.capture_frame(&VideoFrame::new(
                        VideoRotation::VideoRotation0,
                        I420Buffer::new(320, 180),
                    ));
                }
            }
        });
        let mut streamer = Self {
            room,
            source,
            publication: None,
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
        let publication = self
            .room
            .local_participant()
            .publish_track(
                LocalTrack::Video(track),
                TrackPublishOptions {
                    source: TrackSource::Screenshare,
                    ..Default::default()
                },
            )
            .await
            .expect("streamer publishes");
        self.publication = Some(publication);
    }

    async fn unpublish(&mut self) {
        let publication = self.publication.take().expect("published");
        self.room
            .local_participant()
            .unpublish_track(&publication.sid())
            .await
            .expect("streamer unpublishes");
    }
}

struct Viewer {
    call: VoiceConnection,
    events: UnboundedReceiver<VoiceEvent>,
    frames: watch::Receiver<Option<Frame>>,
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
        );
        Self {
            call,
            events,
            frames,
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
                if self.frames.borrow_and_update().is_some() {
                    return;
                }
            }
        })
        .await
        .expect("frames arrive");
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
                        let showing = frames.borrow_and_update().is_some();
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
