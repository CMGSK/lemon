//! The LiveKit room behind a voice call. It publishes the microphone, plays
//! everyone else's, and hands screen share events to [`Screenshare`].

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use futures::channel::mpsc::{self, UnboundedReceiver, UnboundedSender};
use livekit::e2ee::key_provider::{KeyProvider, KeyProviderOptions};
use livekit::e2ee::{E2eeOptions, EncryptionType};
use livekit::options::{AudioEncoding, TrackPublishOptions};
use livekit::prelude::*;
use tokio::sync::watch;

use super::forward::Frame;
use super::input_volume::InputVolume;
use super::playback::StreamAudio;
use super::screenshare::{LiveStream, Screenshare, parse_identity};
use super::share::{Share, ShareId};
use super::share_settings::ShareSettings;
use super::speaking::Speaking;
use super::stats::StreamStats;
use super::viewers::{StreamViewer, Viewers};
use super::{devices, playback};
use crate::api::VoiceServer;
use crate::runtime::RUNTIME;
use crate::settings::AudioSettings;

#[derive(Debug)]
pub enum VoiceEvent {
    /// Sent again when a streamer republishes.
    StreamStarted(LiveStream),
    /// A watched stream only ends once it has had time to come back.
    StreamEnded(ParticipantIdentity),
    /// The watched streamer's, about once a second while frames arrive.
    Stats(ParticipantIdentity, Box<StreamStats>),
    /// The voice connection ids talking right now, ours included.
    Speaking(HashSet<String>),
    /// Our share went live, once the first frame was published.
    ShareStarted(ShareId),
    /// Our share ended without being asked to: the picker was cancelled, the
    /// capture ended, or publishing failed.
    ShareEnded(ShareId),
    Disconnected(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Microphone {
    /// At most `bitrate` bits per second, the channel's.
    Publish { bitrate: u64 },
    /// Listen only, so the live tests never record.
    #[cfg(test)]
    Off,
}

/// Dropping the connection leaves the room.
pub struct VoiceConnection {
    requests: UnboundedSender<Request>,
    viewers: Arc<Viewers>,
}

enum Request {
    Watch(Option<ParticipantIdentity>),
    /// Whether any view shows the watched stream, which pauses its video
    /// while none does.
    ShowStream(bool),
    /// Deafened silences everyone else.
    Mute {
        muted: bool,
        deafened: bool,
    },
    StartShare(ShareId, ShareSettings),
    ConfigureShare(ShareSettings),
    StopSharing,
    StreamAudio(StreamAudio),
    Audio(AudioSettings),
    MicBitrate(u64),
}

impl VoiceConnection {
    pub fn connect(
        server: &VoiceServer,
        microphone: Microphone,
        settings: AudioSettings,
    ) -> (
        Self,
        UnboundedReceiver<VoiceEvent>,
        watch::Receiver<Option<Frame>>,
    ) {
        let (sender, requests) = mpsc::unbounded();
        let (events, received) = mpsc::unbounded();
        let (frames, latest) = watch::channel(None);
        let options = room_options(server);
        let (endpoint, token) = (server.endpoint.clone(), server.token.clone());
        let me = server.connection_id.clone();
        RUNTIME.spawn(async move {
            // Plays subscribed audio tracks, and records once the mic track is
            // published.
            let audio = PlatformAudio::new()
                .inspect_err(|error| eprintln!("voice: no audio device: {error}"))
                .ok();
            if let Some(audio) = &audio {
                devices::choose_input(audio, settings.input.device.as_deref());
                devices::choose_output(audio, settings.output.device.as_deref());
            }
            let input_volume = InputVolume::start(settings.input.volume);
            match Room::connect(&endpoint, &token, options).await {
                Ok((room, room_events)) => {
                    let mic = match (audio.as_ref(), microphone) {
                        (Some(audio), Microphone::Publish { bitrate }) => {
                            publish_microphone(&room, audio, bitrate).await
                        }
                        _ => None,
                    };
                    let live = Live {
                        room,
                        mic: mic.map(|mic| (mic, me)),
                        speaking: Speaking::default(),
                        deafened: false,
                        share: None,
                        stream_audio: StreamAudio::default(),
                        screenshare: Screenshare::new(events.clone(), frames),
                        events,
                        audio,
                        input_volume,
                        settings,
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
        let viewers = Viewers::new({
            let requests = sender.clone();
            move |shown| {
                requests.unbounded_send(Request::ShowStream(shown)).ok();
            }
        });
        (
            Self {
                requests: sender,
                viewers,
            },
            received,
            latest,
        )
    }

    /// Subscribes to one streamer's screen share and its audio, dropping the
    /// one watched before.
    pub fn watch(&self, streamer: Option<ParticipantIdentity>) {
        self.requests.unbounded_send(Request::Watch(streamer)).ok();
    }

    /// The watched stream's video only comes in while a viewer is open.
    pub fn view_stream(&self) -> StreamViewer {
        self.viewers.open()
    }

    pub fn mute(&self, muted: bool, deafened: bool) {
        let request = Request::Mute { muted, deafened };
        self.requests.unbounded_send(request).ok();
    }

    /// Asks which screen to share, in place of any running share. Its events
    /// carry `id`.
    pub fn share(&self, id: ShareId, settings: ShareSettings) {
        self.requests
            .unbounded_send(Request::StartShare(id, settings))
            .ok();
    }

    /// Changes the running share, if there is one.
    pub fn configure_share(&self, settings: ShareSettings) {
        self.requests
            .unbounded_send(Request::ConfigureShare(settings))
            .ok();
    }

    pub fn stop_sharing(&self) {
        self.requests.unbounded_send(Request::StopSharing).ok();
    }

    /// Changes the published mic's bitrate in place.
    pub fn set_mic_bitrate(&self, bitrate: u64) {
        self.requests
            .unbounded_send(Request::MicBitrate(bitrate))
            .ok();
    }

    /// Moves the call to other devices, or changes how loud they are.
    pub fn set_audio(&self, settings: AudioSettings) {
        self.requests.unbounded_send(Request::Audio(settings)).ok();
    }

    /// How the watched stream's audio plays.
    pub(super) fn set_stream_audio(&self, audio: StreamAudio) {
        self.requests
            .unbounded_send(Request::StreamAudio(audio))
            .ok();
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

async fn publish_microphone(
    room: &Room,
    audio: &PlatformAudio,
    bitrate: u64,
) -> Option<LocalAudioTrack> {
    let track = LocalAudioTrack::create_audio_track("microphone", audio.rtc_source());
    let options = TrackPublishOptions {
        source: TrackSource::Microphone,
        audio_encoding: Some(AudioEncoding {
            max_bitrate: bitrate,
        }),
        ..Default::default()
    };
    // Without SPEAK the grant can't publish, and the member still listens.
    if let Err(error) = room
        .local_participant()
        .publish_track(LocalTrack::Audio(track.clone()), options)
        .await
    {
        eprintln!("voice: listening only: {error}");
        return None;
    }
    Some(track)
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
    /// Our published mic and our connection id.
    mic: Option<(LocalAudioTrack, String)>,
    speaking: Speaking,
    deafened: bool,
    share: Option<Share>,
    stream_audio: StreamAudio,
    audio: Option<PlatformAudio>,
    input_volume: InputVolume,
    settings: AudioSettings,
}

impl Live {
    async fn run(
        mut self,
        mut room_events: tokio::sync::mpsc::UnboundedReceiver<RoomEvent>,
        mut requests: UnboundedReceiver<Request>,
    ) {
        let mut tick = tokio::time::interval(Duration::from_millis(100));
        loop {
            tokio::select! {
                // A call muted before the room connected must mute right away.
                biased;
                request = requests.next() => match request {
                    Some(Request::Watch(streamer)) => self.screenshare.watch(&self.room, streamer),
                    Some(Request::ShowStream(shown)) => self.screenshare.show(&self.room, shown),
                    Some(Request::Mute { muted, deafened }) => self.mute(muted, deafened),
                    Some(Request::StartShare(id, settings)) => self.share(id, settings),
                    Some(Request::ConfigureShare(settings)) => {
                        if let Some(share) = &self.share {
                            share.configure(settings);
                        }
                    }
                    Some(Request::StopSharing) => self.share = None,
                    Some(Request::StreamAudio(audio)) => {
                        self.stream_audio = audio;
                        self.apply_volumes();
                    }
                    Some(Request::Audio(settings)) => self.set_audio(settings),
                    Some(Request::MicBitrate(bitrate)) => {
                        if let Some((mic, _)) = &self.mic {
                            webrtc_sys::set_sender_max_bitrate(&mic.rtc_track().id(), Some(bitrate));
                        }
                    }
                    None => break,
                },
                _ = tick.tick() => self.update_speaking().await,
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
        self.share = None;
        self.screenshare.stop();
        self.room.close().await.ok();
    }

    /// Replaces any running share, which unpublishes as it stops.
    fn share(&mut self, id: ShareId, settings: ShareSettings) {
        let local = self.room.local_participant();
        self.share = Some(Share::start(id, settings, local, self.events.clone()));
    }

    fn set_audio(&mut self, settings: AudioSettings) {
        if let Some(audio) = &self.audio {
            let (input, output) = (&settings.input.device, &settings.output.device);
            if *input != self.settings.input.device {
                devices::choose_input(audio, input.as_deref());
            }
            if *output != self.settings.output.device {
                devices::choose_output(audio, output.as_deref());
            }
        }
        self.input_volume.set(settings.input.volume);
        self.settings = settings;
        self.apply_volumes();
    }

    fn apply_volumes(&self) {
        for participant in self.room.remote_participants().into_values() {
            for publication in participant.track_publications().into_values() {
                self.apply_volume(&publication);
            }
        }
    }

    fn apply_volume(&self, publication: &RemoteTrackPublication) {
        playback::apply(self.settings.output.volume, self.stream_audio, publication);
    }

    fn mute(&mut self, muted: bool, deafened: bool) {
        if let Some((mic, _)) = &self.mic {
            match muted {
                true => mic.mute(),
                false => mic.unmute(),
            }
        }
        self.deafened = deafened;
        let participants = self.room.remote_participants();
        let publications = participants
            .values()
            .flat_map(|participant| participant.track_publications().into_values());
        for publication in publications {
            if let Some(RemoteTrack::Audio(track)) = publication.track() {
                play(&track, !deafened);
            }
        }
    }

    async fn update_speaking(&mut self) {
        if let Some((mic, me)) = &self.mic
            && !mic.is_muted()
        {
            self.speaking.sample_mic(me, mic).await;
        }
        if let Some(speaking) = self.speaking.changed() {
            self.events
                .unbounded_send(VoiceEvent::Speaking(speaking))
                .ok();
        }
    }

    /// Returns false once the room is gone.
    fn handle(&mut self, event: RoomEvent) -> bool {
        if let RoomEvent::TrackSubscribed {
            track: RemoteTrack::Audio(track),
            publication,
            ..
        } = &event
        {
            play(track, !self.deafened);
            self.apply_volume(publication);
        }
        match &event {
            RoomEvent::Connected {
                participants_with_tracks,
            } => participants_with_tracks
                .iter()
                .flat_map(|(_, publications)| publications)
                .for_each(subscribe_microphone),
            RoomEvent::TrackPublished { publication, .. } => subscribe_microphone(publication),
            RoomEvent::TrackSubscribed {
                track: RemoteTrack::Audio(track),
                publication,
                participant,
            } if publication.source() == TrackSource::Microphone => {
                if let Some((_, connection_id)) = parse_identity(participant.identity().as_str()) {
                    self.speaking.tap(connection_id, track);
                }
            }
            RoomEvent::TrackUnsubscribed {
                publication,
                participant,
                ..
            } if publication.source() == TrackSource::Microphone => {
                if let Some((_, connection_id)) = parse_identity(participant.identity().as_str()) {
                    self.speaking.untap(&connection_id);
                }
            }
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

fn play(track: &RemoteAudioTrack, playing: bool) {
    match playing {
        true => track.enable(),
        false => track.disable(),
    }
}

/// Waits until `deadline`, or forever without one.
async fn sleep_until(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(deadline.into()).await,
        None => std::future::pending().await,
    }
}
