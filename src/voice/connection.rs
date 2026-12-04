//! The LiveKit room a grant connects to, with the microphone published.
//! WebRTC's audio device module handles the default microphone and output.

use std::sync::Arc;

use livekit::prelude::*;

use crate::api::VoiceGrant;
use crate::runtime::RUNTIME;

#[derive(Debug, thiserror::Error)]
pub enum VoiceError {
    #[error("this channel needs encryption or peer-to-peer, which lemon can't do yet")]
    Unsupported,
    #[error("couldn't open the microphone or speakers: {0}")]
    Audio(#[from] AudioError),
    #[error("couldn't connect to the voice server: {0}")]
    Room(#[from] RoomError),
    #[error("the voice task stopped unexpectedly: {0}")]
    Interrupted(#[from] tokio::task::JoinError),
}

/// Leaves the room when dropped.
pub struct VoiceConnection {
    room: Arc<Room>,
    /// Keeps the microphone and speakers open.
    _audio: PlatformAudio,
}

impl VoiceConnection {
    /// Must run on the tokio runtime.
    pub async fn connect(grant: VoiceGrant) -> Result<Self, VoiceError> {
        let (Some(endpoint), Some(token), None) = (&grant.endpoint, &grant.token, &grant.e2ee_key)
        else {
            return Err(VoiceError::Unsupported);
        };
        let audio = PlatformAudio::new()?;
        let (room, _events) = Room::connect(endpoint, token, RoomOptions::default()).await?;
        let microphone = LocalAudioTrack::create_audio_track("microphone", audio.rtc_source());
        let options = TrackPublishOptions {
            source: TrackSource::Microphone,
            ..Default::default()
        };
        // Without SPEAK the grant can't publish, and the member still listens.
        if let Err(error) = room
            .local_participant()
            .publish_track(LocalTrack::Audio(microphone), options)
            .await
        {
            eprintln!("voice: listening only: {error}");
        }
        Ok(Self {
            room: Arc::new(room),
            _audio: audio,
        })
    }
}

impl Drop for VoiceConnection {
    fn drop(&mut self) {
        let room = self.room.clone();
        RUNTIME.spawn(async move { room.close().await.ok() });
    }
}
