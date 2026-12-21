//! Voice channels, from joining one through the gateway to watching the
//! screen shares in it, or sharing our own — built on `str0m`, PipeWire and
//! lemon-video. Knows nothing about chat state or rendering.

mod audio;
mod connection;
mod lifecycle;
#[cfg(test)]
mod live_tests;
mod preview;
mod rtc;
mod share;
mod types;
mod watch;

pub use audio::denoise::{self, NoiseSuppression};
pub use audio::devices::AudioDevices;
pub use audio::io::DeviceStatus;
pub use audio::mic_test::{MicMeterFrame, MicTest, MicTrace};
pub use audio::muted_voice::MutedVoice;
pub use audio::playback::{StreamAudio, UserAudio};
pub use audio::settings::{AudioSettings, DeviceSettings};
pub use audio::volumes::StreamVolumes;
pub use connection::{Microphone, VoiceConnection, VoiceEvent};
pub use preview::schedule::PreviewSchedule;
pub use preview::uploader::PreviewUploader;
pub use share::ShareId;
pub use types::{ParticipantIdentity, TrackSid};
pub use watch::LiveStream;
pub use watch::forward::{Frame, FrameSize, frame_sizes};
pub use watch::stats::{StreamStats, VideoStats};
pub use watch::viewers::StreamViewer;
