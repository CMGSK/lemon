//! A connection to a voice channel's LiveKit room: it publishes the mic, plays
//! everyone else's, lists who is screen sharing, decodes the one stream being
//! watched, and plays that stream's audio.

#[cfg(test)]
mod live_tests;
pub mod stats;

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use futures::channel::mpsc::{self, UnboundedReceiver, UnboundedSender};
use gpui_kit::RenderImage;
use livekit::e2ee::key_provider::{KeyProvider, KeyProviderOptions};
use livekit::e2ee::{E2eeOptions, EncryptionType};
use livekit::options::TrackPublishOptions;
use livekit::prelude::*;
use livekit::track::VideoQuality;
use livekit::webrtc::native::yuv_helper;
use livekit::webrtc::prelude::{I420Buffer, VideoBuffer, VideoBufferType};
use livekit::webrtc::video_frame::native::VideoFrameBufferExt as _;
use livekit::webrtc::video_stream::native::NativeVideoStream;
use tokio::sync::watch;
use tokio::task::JoinHandle;

use crate::api::{UserId, VoiceServer};
use crate::runtime::RUNTIME;
use stats::{LocalCounters, Snapshot, StreamStats};

/// How long a watched share may be missing while its streamer is still in the
/// room, as when they republish after a codec change. Fluxer waits as long.
const REPUBLISH_GRACE: Duration = Duration::from_secs(4);

/// How long a watched share may be missing after its streamer left the room
/// or we reconnected, which both need the streamer to rejoin and republish.
const REJOIN_GRACE: Duration = Duration::from_secs(15);

/// A streamer has at most one stream, which outlives the tracks they publish
/// it on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveStream {
    pub streamer: ParticipantIdentity,
    pub user_id: UserId,
    /// The streamer's voice connection, which names the stream to the gateway.
    pub connection_id: String,
}

#[derive(Debug)]
pub enum VoiceEvent {
    /// Sent again when a streamer republishes.
    StreamStarted(LiveStream),
    /// A watched stream only ends once it has had time to come back.
    StreamEnded(ParticipantIdentity),
    /// The watched streamer's, about once a second while frames arrive.
    Stats(ParticipantIdentity, Box<StreamStats>),
    Disconnected(String),
}

/// The latest decoded frame of the watched stream.
#[derive(Clone)]
pub struct Frame {
    pub streamer: ParticipantIdentity,
    pub image: Arc<RenderImage>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Microphone {
    Publish,
    /// Listen only, so the live tests never record.
    #[cfg(test)]
    Off,
}

/// Dropping the call leaves the room.
pub struct VoiceCall {
    watch: UnboundedSender<Option<ParticipantIdentity>>,
}

impl VoiceCall {
    pub fn connect(
        server: &VoiceServer,
        microphone: Microphone,
    ) -> (
        Self,
        UnboundedReceiver<VoiceEvent>,
        watch::Receiver<Option<Frame>>,
    ) {
        let (watch, requests) = mpsc::unbounded();
        let (events, received) = mpsc::unbounded();
        let (frames, latest) = watch::channel(None);
        let mut options = RoomOptions::default();
        options.auto_subscribe = false;
        options.encryption = server.e2ee_key.as_ref().map(|key| E2eeOptions {
            encryption_type: EncryptionType::Gcm,
            key_provider: KeyProvider::with_shared_key(
                KeyProviderOptions::default(),
                key.as_bytes().to_vec(),
            ),
        });
        let (endpoint, token) = (server.endpoint.clone(), server.token.clone());
        RUNTIME.spawn(async move {
            // Plays subscribed audio tracks on the default output, and records
            // the default input once the mic track is published.
            let audio = PlatformAudio::new()
                .inspect_err(|error| eprintln!("voice: no audio device: {error}"))
                .ok();
            match Room::connect(&endpoint, &token, options).await {
                Ok((room, room_events)) => {
                    if let Some(audio) =
                        audio.as_ref().filter(|_| microphone == Microphone::Publish)
                    {
                        publish_microphone(&room, audio).await;
                    }
                    let call = Call {
                        room,
                        events,
                        frames,
                        watched: None,
                        forwarder: None,
                        _audio: audio,
                    };
                    call.run(room_events, requests).await;
                }
                Err(error) => {
                    events
                        .unbounded_send(VoiceEvent::Disconnected(error.to_string()))
                        .ok();
                }
            }
        });
        (Self { watch }, received, latest)
    }

    /// Subscribes to one streamer's screen share and its audio, dropping the
    /// one watched before.
    pub fn watch(&self, streamer: Option<ParticipantIdentity>) {
        self.watch.unbounded_send(streamer).ok();
    }
}

struct Call {
    room: Room,
    events: UnboundedSender<VoiceEvent>,
    frames: watch::Sender<Option<Frame>>,
    watched: Option<Watched>,
    forwarder: Option<JoinHandle<()>>,
    _audio: Option<PlatformAudio>,
}

async fn publish_microphone(room: &Room, audio: &PlatformAudio) {
    let track = LocalAudioTrack::create_audio_track("microphone", audio.rtc_source());
    let options = TrackPublishOptions {
        source: TrackSource::Microphone,
        ..Default::default()
    };
    // Without SPEAK the grant can't publish, and the member still listens.
    if let Err(error) = room
        .local_participant()
        .publish_track(LocalTrack::Audio(track), options)
        .await
    {
        eprintln!("voice: listening only: {error}");
    }
}

struct Watched {
    streamer: ParticipantIdentity,
    video: Video,
    /// Subscribed, so it plays until it is unsubscribed or unpublished.
    audio: Option<RemoteTrackPublication>,
}

#[derive(PartialEq)]
enum Video {
    /// Subscribed to this share.
    Live(TrackSid),
    /// The streamer has no share, and the watch ends at `gives_up` unless one
    /// comes back. It does not end while the room is reconnecting.
    Missing { gives_up: Option<Instant> },
}

impl Call {
    async fn run(
        mut self,
        mut room_events: tokio::sync::mpsc::UnboundedReceiver<RoomEvent>,
        mut requests: UnboundedReceiver<Option<ParticipantIdentity>>,
    ) {
        loop {
            let gives_up = match &self.watched {
                Some(Watched {
                    video: Video::Missing { gives_up },
                    ..
                }) => *gives_up,
                _ => None,
            };
            tokio::select! {
                request = requests.next() => match request {
                    Some(streamer) => self.watch(streamer),
                    None => break,
                },
                event = room_events.recv() => match event {
                    Some(event) => {
                        if !self.handle(event) {
                            break;
                        }
                    }
                    None => break,
                },
                () = sleep_until(gives_up) => self.give_up(),
            }
        }
        self.stop_forwarding();
        self.room.close().await.ok();
    }

    /// Returns false once the room is gone.
    fn handle(&mut self, event: RoomEvent) -> bool {
        match event {
            RoomEvent::Connected {
                participants_with_tracks,
            } => {
                for (participant, publications) in participants_with_tracks {
                    for publication in publications {
                        self.published(&participant, &publication);
                    }
                }
            }
            RoomEvent::TrackPublished {
                publication,
                participant,
            } => self.published(&participant, &publication),
            RoomEvent::TrackUnpublished {
                publication,
                participant,
            } => {
                if matches!(
                    publication.source(),
                    TrackSource::Screenshare | TrackSource::ScreenshareAudio
                ) {
                    self.sync(&participant.identity());
                }
            }
            // Its tracks were unpublished just before, but a watched share
            // now has longer to come back.
            RoomEvent::ParticipantDisconnected(participant) => {
                if self.is_watching(&participant.identity()) {
                    self.sync(&participant.identity());
                }
            }
            RoomEvent::TrackSubscribed {
                track: RemoteTrack::Video(track),
                publication,
                participant,
            } => {
                if self.is_watched(&publication.sid()) {
                    self.forward(track, publication.sid(), participant);
                }
            }
            RoomEvent::TrackUnsubscribed { publication, .. } => {
                if self.is_watched(&publication.sid()) {
                    self.stop_forwarding();
                }
            }
            RoomEvent::TrackSubscriptionFailed {
                track_sid, error, ..
            } => eprintln!("voice: could not subscribe to {track_sid}: {error}"),
            RoomEvent::Reconnecting => self.set_gives_up(None),
            RoomEvent::Reconnected => self.set_gives_up(Some(Instant::now() + REJOIN_GRACE)),
            RoomEvent::Disconnected { reason } => {
                self.events
                    .unbounded_send(VoiceEvent::Disconnected(format!("{reason:?}")))
                    .ok();
                return false;
            }
            _ => {}
        }
        true
    }

    fn published(&mut self, participant: &RemoteParticipant, publication: &RemoteTrackPublication) {
        match publication.source() {
            TrackSource::Screenshare => {
                let identity = participant.identity();
                match parse_identity(identity.as_str()) {
                    Some((user_id, connection_id)) => {
                        let stream = LiveStream {
                            streamer: identity,
                            user_id,
                            connection_id,
                        };
                        self.events
                            .unbounded_send(VoiceEvent::StreamStarted(stream))
                            .ok();
                    }
                    None => {
                        eprintln!("voice: ignoring a stream from unrecognized identity {identity}");
                    }
                }
            }
            TrackSource::ScreenshareAudio => {}
            TrackSource::Microphone => {
                publication.set_subscribed(true);
                return;
            }
            _ => return,
        }
        self.sync(&participant.identity());
    }

    /// Brings the watch up to date with what a streamer publishes now, or ends
    /// their stream if they publish none and it is not watched. Events arrive
    /// after the room has changed, so this reads the room rather than them.
    fn sync(&mut self, streamer: &ParticipantIdentity) {
        let participant = self.room.remote_participants().remove(streamer);
        let publications = participant
            .as_ref()
            .map(|participant| participant.track_publications())
            .unwrap_or_default();
        let Some(watched) = self
            .watched
            .as_mut()
            .filter(|watched| watched.streamer == *streamer)
        else {
            if !publications
                .values()
                .any(|publication| publication.source() == TrackSource::Screenshare)
            {
                self.events
                    .unbounded_send(VoiceEvent::StreamEnded(streamer.clone()))
                    .ok();
            }
            return;
        };

        if watched
            .audio
            .as_ref()
            .is_some_and(|audio| !publications.contains_key(&audio.sid()))
        {
            watched.audio = None;
        }
        if watched.audio.is_none() {
            watched.audio = screenshare_audio(
                publications
                    .values()
                    .map(|publication| (publication.sid(), publication.source(), publication)),
            )
            .cloned();
            if let Some(audio) = &watched.audio {
                audio.set_subscribed(true);
            }
        }

        if let Video::Live(current) = &watched.video
            && publications.contains_key(current)
        {
            return;
        }
        let share = publications
            .into_values()
            .find(|publication| publication.source() == TrackSource::Screenshare);
        match (share, participant) {
            (Some(share), Some(participant)) => {
                share.set_subscribed(true);
                share.set_video_quality(VideoQuality::High);
                watched.video = Video::Live(share.sid());
                // Already subscribed, so no TrackSubscribed event will follow.
                if let Some(RemoteTrack::Video(video)) = share.track() {
                    self.forward(video, share.sid(), participant);
                }
            }
            (_, participant) => {
                let grace = if participant.is_some() {
                    REPUBLISH_GRACE
                } else {
                    REJOIN_GRACE
                };
                let gives_up = Instant::now() + grace;
                match &mut watched.video {
                    Video::Live(_) => {
                        watched.video = Video::Missing {
                            gives_up: Some(gives_up),
                        };
                        self.stop_forwarding();
                    }
                    Video::Missing { gives_up: Some(at) } => *at = (*at).max(gives_up),
                    Video::Missing { gives_up: None } => {}
                }
            }
        }
    }

    /// Reconnecting pauses the wait for a missing share, as only the room can
    /// bring it back.
    fn set_gives_up(&mut self, at: Option<Instant>) {
        if let Some(Watched {
            video: Video::Missing { gives_up },
            ..
        }) = &mut self.watched
        {
            *gives_up = at;
        }
    }

    fn give_up(&mut self) {
        let Some(watched) = self.watched.take() else {
            return;
        };
        // The audio can outlive its video when only the video is stopped.
        if let Some(audio) = watched.audio {
            audio.set_subscribed(false);
        }
        self.events
            .unbounded_send(VoiceEvent::StreamEnded(watched.streamer))
            .ok();
    }

    fn is_watching(&self, streamer: &ParticipantIdentity) -> bool {
        self.watched
            .as_ref()
            .is_some_and(|watched| watched.streamer == *streamer)
    }

    fn is_watched(&self, track: &TrackSid) -> bool {
        self.watched
            .as_ref()
            .is_some_and(|watched| watched.video == Video::Live(track.clone()))
    }

    fn watch(&mut self, streamer: Option<ParticipantIdentity>) {
        if self.watched.as_ref().map(|watched| &watched.streamer) == streamer.as_ref() {
            return;
        }
        if let Some(previous) = self.watched.take() {
            if let Video::Live(video) = &previous.video
                && let Some(participant) = self.room.remote_participants().get(&previous.streamer)
                && let Some(video) = participant.track_publications().get(video)
            {
                video.set_subscribed(false);
            }
            if let Some(audio) = previous.audio {
                audio.set_subscribed(false);
            }
        }
        self.stop_forwarding();
        let Some(streamer) = streamer else {
            return;
        };
        self.watched = Some(Watched {
            streamer: streamer.clone(),
            video: Video::Missing {
                gives_up: Some(Instant::now() + REPUBLISH_GRACE),
            },
            audio: None,
        });
        self.sync(&streamer);
    }

    /// Forwards the watched stream's frames and polls its stats.
    fn forward(
        &mut self,
        track: RemoteVideoTrack,
        track_sid: TrackSid,
        streamer: RemoteParticipant,
    ) {
        self.stop_forwarding();
        let frames = self.frames.clone();
        let events = self.events.clone();
        self.forwarder = Some(RUNTIME.spawn(async move {
            let counters = Counters::default();
            let identity = streamer.identity();
            tokio::join!(
                forward_frames(&track, &identity, &frames, &counters),
                poll_stats(&track, &track_sid, &streamer, &counters, &events),
            );
        }));
    }

    fn stop_forwarding(&mut self) {
        if let Some(forwarder) = self.forwarder.take() {
            forwarder.abort();
        }
        self.frames.send_replace(None);
    }
}

/// Our side of the stats: frames out of the decoder and the time spent
/// converting them.
#[derive(Default)]
struct Counters {
    frames: AtomicU64,
    convert_nanos: AtomicU64,
}

impl Counters {
    fn load(&self) -> LocalCounters {
        LocalCounters {
            frames: self.frames.load(Ordering::Relaxed),
            convert_time: Duration::from_nanos(self.convert_nanos.load(Ordering::Relaxed)),
        }
    }
}

async fn forward_frames(
    track: &RemoteVideoTrack,
    streamer: &ParticipantIdentity,
    frames: &watch::Sender<Option<Frame>>,
    counters: &Counters,
) {
    // Holds one frame and drops older ones when the UI falls behind.
    let mut stream = NativeVideoStream::new(track.rtc_track());
    while let Some(frame) = stream.next().await {
        let started = Instant::now();
        let image = render_image(&*frame.buffer);
        let nanos = started.elapsed().as_nanos().try_into().unwrap_or(u64::MAX);
        counters.frames.fetch_add(1, Ordering::Relaxed);
        counters.convert_nanos.fetch_add(nanos, Ordering::Relaxed);
        let Some(image) = image else {
            continue;
        };
        frames.send_replace(Some(Frame {
            streamer: streamer.clone(),
            image,
        }));
    }
}

/// Sends the watched stream's stats about once a second until aborted.
async fn poll_stats(
    track: &RemoteVideoTrack,
    track_sid: &TrackSid,
    streamer: &RemoteParticipant,
    counters: &Counters,
    events: &UnboundedSender<VoiceEvent>,
) {
    let mut ticks = tokio::time::interval(Duration::from_secs(1));
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut previous: Option<(Instant, Snapshot)> = None;
    loop {
        ticks.tick().await;
        let video = match track.get_stats().await {
            Ok(video) => video,
            Err(error) => {
                eprintln!("voice: no stats for {track_sid}: {error}");
                continue;
            }
        };
        // Only a subscribed publication has a track.
        let audio = screenshare_audio(
            streamer
                .track_publications()
                .into_values()
                .map(|publication| (publication.sid(), publication.source(), publication)),
        )
        .and_then(|publication| publication.track());
        let audio = match audio {
            Some(RemoteTrack::Audio(audio)) => audio.get_stats().await.ok(),
            _ => None,
        };
        let now = Instant::now();
        let snapshot = Snapshot::parse(&video, audio.as_deref(), counters.load());
        let (elapsed, before) = match &previous {
            Some((at, before)) => ((now - *at).as_secs_f64(), Some(before)),
            None => (0.0, None),
        };
        let stats = stats::derive(track_sid.clone(), before, &snapshot, elapsed);
        if events
            .unbounded_send(VoiceEvent::Stats(streamer.identity(), Box::new(stats)))
            .is_err()
        {
            return;
        }
        previous = Some((now, snapshot));
    }
}

/// Waits until `deadline`, or forever without one.
async fn sleep_until(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(deadline.into()).await,
        None => std::future::pending().await,
    }
}

/// Picks a streamer's screen share audio among their publications, the lowest
/// SID if there are several so the choice is stable.
fn screenshare_audio<T>(
    publications: impl IntoIterator<Item = (TrackSid, TrackSource, T)>,
) -> Option<T> {
    publications
        .into_iter()
        .filter(|(_, source, _)| *source == TrackSource::ScreenshareAudio)
        .min_by(|(a, ..), (b, ..)| a.cmp(b))
        .map(|(.., publication)| publication)
}

/// LiveKit identities look like `user_{user id}_{connection id}`.
fn parse_identity(identity: &str) -> Option<(UserId, String)> {
    let (user, connection) = identity.strip_prefix("user_")?.split_once('_')?;
    if user.is_empty() || !user.bytes().all(|byte| byte.is_ascii_digit()) || connection.is_empty() {
        return None;
    }
    Some((UserId::new(user), connection.to_owned()))
}

fn render_image(buffer: &dyn VideoBuffer) -> Option<Arc<RenderImage>> {
    let converted;
    let i420 = match buffer.buffer_type() {
        VideoBufferType::I420 => buffer.as_i420()?,
        other => {
            converted = match other {
                VideoBufferType::Native => buffer.as_native()?.to_i420(),
                VideoBufferType::I420A => buffer.as_i420a()?.to_i420(),
                VideoBufferType::I422 => buffer.as_i422()?.to_i420(),
                VideoBufferType::I444 => buffer.as_i444()?.to_i420(),
                VideoBufferType::I010 => buffer.as_i010()?.to_i420(),
                VideoBufferType::NV12 => buffer.as_nv12()?.to_i420(),
                _ => return None,
            };
            &converted
        }
    };
    let (width, height) = (i420.width(), i420.height());
    let pixels = image::RgbaImage::from_raw(width, height, i420_to_bgra(i420))?;
    Some(Arc::new(RenderImage::new([image::Frame::new(pixels)])))
}

/// GPUI stores render images as BGRA, which libyuv calls ARGB.
fn i420_to_bgra(buffer: &I420Buffer) -> Vec<u8> {
    let (width, height) = (buffer.width(), buffer.height());
    let (stride_y, stride_u, stride_v) = buffer.strides();
    let (y, u, v) = buffer.data();
    let mut bgra = vec![0; width as usize * height as usize * 4];
    yuv_helper::i420_to_argb(
        y,
        stride_y,
        u,
        stride_u,
        v,
        stride_v,
        &mut bgra,
        width * 4,
        width as i32,
        height as i32,
    );
    bgra
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identities_name_the_user_and_connection() {
        let (user, connection) = parse_identity("user_1234_abc_def").unwrap();
        assert_eq!(user, UserId::new("1234"));
        assert_eq!(connection, "abc_def");
    }

    #[test]
    fn malformed_identities_are_rejected() {
        for identity in [
            "",
            "user_",
            "user__abc",
            "user_1234",
            "user_1234_",
            "user_12a4_abc",
            "bot_1234_abc",
            "1234_abc",
        ] {
            assert_eq!(parse_identity(identity), None, "{identity:?}");
        }
    }

    fn sid(sid: &str) -> TrackSid {
        TrackSid::try_from(sid.to_owned()).unwrap()
    }

    #[test]
    fn screenshare_audio_is_picked_over_other_tracks() {
        let publications = [
            (sid("TR_mic"), TrackSource::Microphone, "mic"),
            (sid("TR_video"), TrackSource::Screenshare, "video"),
            (sid("TR_audio"), TrackSource::ScreenshareAudio, "audio"),
            (sid("TR_camera"), TrackSource::Camera, "camera"),
        ];
        assert_eq!(screenshare_audio(publications), Some("audio"));
    }

    #[test]
    fn microphones_are_never_picked() {
        let publications = [
            (sid("TR_mic"), TrackSource::Microphone, "mic"),
            (sid("TR_video"), TrackSource::Screenshare, "video"),
        ];
        assert_eq!(screenshare_audio(publications), None);
    }

    #[test]
    fn the_lowest_screenshare_audio_sid_wins() {
        let publications = [
            (sid("TR_b"), TrackSource::ScreenshareAudio, "b"),
            (sid("TR_a"), TrackSource::ScreenshareAudio, "a"),
        ];
        assert_eq!(screenshare_audio(publications), Some("a"));
    }

    #[test]
    fn red_converts_to_bgra_red() {
        let mut buffer = I420Buffer::new(4, 2);
        let (y, u, v) = buffer.data_mut();
        y.fill(81);
        u.fill(90);
        v.fill(240);
        let bgra = i420_to_bgra(&buffer);
        assert_eq!(bgra.len(), 4 * 2 * 4);
        let (pixels, rest) = bgra.as_chunks::<4>();
        assert!(rest.is_empty());
        for pixel in pixels {
            assert_eq!(*pixel, [0, 0, 254, 255]);
        }
    }
}
