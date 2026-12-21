//! Voice channels, from joining one through the gateway to watching the
//! screen shares in it, or sharing our own — built on `str0m`, PipeWire and
//! lemon-video. Knows nothing about chat state or rendering.

mod audio;
mod audio_io;
mod audio_settings;
mod connection;
pub mod denoise;
mod desktop_audio;
mod devices;
mod forward;
mod lifecycle;
#[cfg(test)]
mod live_tests;
mod mic_test;
mod muted_voice;
mod opus;
mod playback;
mod preview_schedule;
mod preview_uploader;
mod rate_controller;
mod rtc;
mod screenshare;
mod share;
mod speaking;
pub mod stats;
pub mod types;
mod viewers;

pub use audio::StreamVolumes;
pub use audio_io::DeviceStatus;
pub use audio_settings::{AudioSettings, DeviceSettings};
pub use connection::{Microphone, VoiceConnection, VoiceEvent};
pub use denoise::NoiseSuppression;
pub use devices::AudioDevices;
pub use forward::{Frame, FrameSize, frame_sizes};
pub use mic_test::{MicMeterFrame, MicTest, MicTrace};
pub use muted_voice::MutedVoice;
pub use playback::{StreamAudio, UserAudio};
pub use preview_schedule::PreviewSchedule;
pub use preview_uploader::PreviewUploader;
pub use screenshare::LiveStream;
pub use share::ShareId;
pub use stats::StreamStats;
pub use types::ParticipantIdentity;
pub use viewers::StreamViewer;
