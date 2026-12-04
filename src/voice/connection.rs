//! The LiveKit room behind a voice call. It publishes the microphone, plays
//! everyone else's, and hands screen share events to [`Screenshare`].

use std::time::Instant;

use futures::StreamExt as _;
use futures::channel::mpsc::{self, UnboundedReceiver, UnboundedSender};
use livekit::e2ee::key_provider::{KeyProvider, KeyProviderOptions};
use livekit::e2ee::{E2eeOptions, EncryptionType};
use livekit::options::TrackPublishOptions;
use livekit::prelude::*;
use tokio::sync::watch;

use super::forward::Frame;
use super::screenshare::{LiveStream, Screenshare};
use super::stats::StreamStats;
use crate::api::VoiceServer;
use crate::runtime::RUNTIME;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Microphone {
    Publish,
    /// Listen only, so the live tests never record.
    #[cfg(test)]
    Off,
}

/// Dropping the connection leaves the room.
pub struct VoiceConnection {
    watch: UnboundedSender<Option<ParticipantIdentity>>,
}

impl VoiceConnection {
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
        let options = room_options(server);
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
                    let live = Live {
                        room,
                        screenshare: Screenshare::new(events.clone(), frames),
                        events,
                        _audio: audio,
                    };
                    live.run(room_events, requests).await;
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

/// Screen shares are only downloaded while watched, so nothing subscribes on
/// its own.
fn room_options(server: &VoiceServer) -> RoomOptions {
    let mut options = RoomOptions::default();
    options.auto_subscribe = false;
    options.encryption = server.e2ee_key.as_ref().map(|key| E2eeOptions {
        encryption_type: EncryptionType::Gcm,
        key_provider: KeyProvider::with_shared_key(
            KeyProviderOptions::default(),
            key.as_bytes().to_vec(),
        ),
    });
    options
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

/// Everyone's microphone plays for as long as they publish it.
fn subscribe_microphone(publication: &RemoteTrackPublication) {
    if publication.source() == TrackSource::Microphone {
        publication.set_subscribed(true);
    }
}

/// The connected room, run on the tokio runtime until the call is dropped or
/// the room disconnects.
struct Live {
    room: Room,
    events: UnboundedSender<VoiceEvent>,
    screenshare: Screenshare,
    _audio: Option<PlatformAudio>,
}

impl Live {
    async fn run(
        mut self,
        mut room_events: tokio::sync::mpsc::UnboundedReceiver<RoomEvent>,
        mut requests: UnboundedReceiver<Option<ParticipantIdentity>>,
    ) {
        loop {
            tokio::select! {
                request = requests.next() => match request {
                    Some(streamer) => self.screenshare.watch(&self.room, streamer),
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
                () = sleep_until(self.screenshare.gives_up()) => self.screenshare.give_up(),
            }
        }
        self.screenshare.stop();
        self.room.close().await.ok();
    }

    /// Returns false once the room is gone.
    fn handle(&mut self, event: RoomEvent) -> bool {
        match &event {
            RoomEvent::Connected {
                participants_with_tracks,
            } => participants_with_tracks
                .iter()
                .flat_map(|(_, publications)| publications)
                .for_each(subscribe_microphone),
            RoomEvent::TrackPublished { publication, .. } => subscribe_microphone(publication),
            RoomEvent::TrackSubscriptionFailed {
                track_sid, error, ..
            } => eprintln!("voice: could not subscribe to {track_sid}: {error}"),
            RoomEvent::Disconnected { reason } => {
                self.events
                    .unbounded_send(VoiceEvent::Disconnected(format!("{reason:?}")))
                    .ok();
                return false;
            }
            _ => {}
        }
        self.screenshare.handle(&self.room, event);
        true
    }
}

/// Waits until `deadline`, or forever without one.
async fn sleep_until(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(deadline.into()).await,
        None => std::future::pending().await,
    }
}
