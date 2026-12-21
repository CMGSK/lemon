//! The LiveKit room behind a voice call (`str0m`, PipeWire, and GStreamer).
//! Publishes our microphone, decodes & plays everyone else's audio, and hands
//! screen share events to [`Screenshare`].

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use futures::channel::mpsc::{self, UnboundedReceiver, UnboundedSender};
use str0m::media::{Frequency, MediaTime};
use tokio::sync::{mpsc as tokio_mpsc, watch};

use crate::AudioSettings;
use crate::audio::io::{AudioEngine, DeviceStatus, PlaybackMixer};
use crate::audio::muted_voice::MutedVoice;
use crate::audio::opus::{OpusDecoder, OpusEncoder};
use crate::audio::playback::{self, StreamAudio};
use crate::audio::speaking::Speaking;
use crate::lifecycle::MicrophoneGate;
use crate::rtc::room::{LiveKitRoom, PublishedTrack, RemotePublication, RoomEvent};
use crate::share::{Share, ShareId};
use crate::types::{ParticipantIdentity, TrackKind, TrackSid, TrackSource};
use crate::watch::forward::Frame;
use crate::watch::stats::StreamStats;
use crate::watch::viewers::{StreamViewer, Viewers};
use crate::watch::{LiveStream, Screenshare, parse_identity};
use fluxer_client::VoiceServer;
use lemon_video::PreviewFrames;
use lemon_video::ShareSettings;
use tokio_util::sync::CancellationToken;

#[derive(Debug)]
pub enum VoiceEvent {
    Connected,
    /// Sent again when a streamer republishes.
    StreamStarted(LiveStream),
    /// A watched stream only ends once it has had time to come back.
    StreamEnded(ParticipantIdentity),
    /// The watched streamer's, about once a second while frames arrive.
    Stats(ParticipantIdentity, Box<StreamStats>),
    /// The voice connection ids talking right now, ours included.
    Speaking(HashSet<String>),
    /// Our share went live, once the first frame was published. Its frames
    /// can be copied for a preview.
    ShareStarted(ShareId, PreviewFrames),
    /// Our share ended without being asked to: the picker was cancelled, the
    /// capture ended, or publishing failed.
    ShareEnded(ShareId),
    ShareAudioUnavailable(ShareId, bool),
    RemoteAudioUnavailable(bool),
    Devices(DeviceStatus),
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
    control: Arc<SessionControl>,
}
impl Drop for VoiceConnection {
    fn drop(&mut self) {
        self.control.close();
    }
}

mod audio;
mod session;
use session::{SessionControl, VoiceSession};
enum Request {
    Watch(Option<ParticipantIdentity>),
    ShowStream(bool),
    Mute { muted: bool, deafened: bool },
    StartShare(ShareId, ShareSettings, CancellationToken),
    ConfigureShare(ShareSettings),
    StopSharing,
    StreamAudio(StreamAudio),
    Audio(AudioSettings),
    MicBitrate(u64),
}

impl VoiceConnection {
    pub fn connect(
        runtime: &tokio::runtime::Handle,
        server: &VoiceServer,
        microphone: Microphone,
        settings: AudioSettings,
        muted: bool,
        deafened: bool,
    ) -> (
        Self,
        UnboundedReceiver<VoiceEvent>,
        watch::Receiver<Option<Frame>>,
    ) {
        let (sender, requests) = mpsc::unbounded();
        let (events, received) = mpsc::unbounded();
        let (frames, latest) = watch::channel(None);

        let control = Arc::new(SessionControl::new(muted, deafened));
        let session = VoiceSession {
            control: control.clone(),
            events,
            requests,
            frames,
        };
        runtime.spawn(session.run(server.clone(), microphone, settings, deafened));
        let viewers = Viewers::new({
            let requests = sender.clone();
            move |shown| {
                requests.unbounded_send(Request::ShowStream(shown)).ok();
            }
        });

        (
            Self {
                requests: sender,
                control,
                viewers,
            },
            received,
            latest,
        )
    }

    pub fn watch(&self, streamer: Option<ParticipantIdentity>) {
        self.requests.unbounded_send(Request::Watch(streamer)).ok();
    }

    pub fn view_stream(&self) -> StreamViewer {
        self.viewers.open()
    }

    pub fn mute(&self, muted: bool, deafened: bool) {
        let muted = muted || deafened;
        self.control.set_muted(muted, deafened);
        self.requests
            .unbounded_send(Request::Mute { muted, deafened })
            .ok();
    }

    /// How loudly you talk while muted, measured on audio that is never sent.
    pub fn muted_voice(&self) -> MutedVoice {
        self.control.muted_voice.clone()
    }

    pub fn share(&self, id: ShareId, settings: ShareSettings) {
        let Some(token) = self.control.start_share() else {
            return;
        };
        self.requests
            .unbounded_send(Request::StartShare(id, settings, token))
            .ok();
    }

    pub fn configure_share(&self, settings: ShareSettings) {
        self.requests
            .unbounded_send(Request::ConfigureShare(settings))
            .ok();
    }

    pub fn stop_sharing(&self) {
        self.control.stop_share();
        self.requests.unbounded_send(Request::StopSharing).ok();
    }

    pub fn set_mic_bitrate(&self, bitrate: u64) {
        self.requests
            .unbounded_send(Request::MicBitrate(bitrate))
            .ok();
    }

    pub fn set_audio(&self, settings: AudioSettings) {
        self.requests.unbounded_send(Request::Audio(settings)).ok();
    }

    pub fn set_stream_audio(&self, audio: StreamAudio) {
        self.requests
            .unbounded_send(Request::StreamAudio(audio))
            .ok();
    }
}
