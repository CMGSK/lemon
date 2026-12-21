//! Voice channels, from joining one through the gateway to watching the
//! screen shares in it, or sharing our own — built on `str0m`, PipeWire,
//! and GStreamer VA-API.

mod audio;
mod audio_io;
mod audio_settings;
mod call;
mod connection;
pub mod denoise;
mod desktop_audio;
mod devices;
mod forward;
mod frame_pixels;
mod lifecycle;
#[cfg(test)]
mod live_tests;
mod mic_test;
mod muted_voice;
mod nv12_frame;
mod opus;
mod playback;
mod preview_image;
mod preview_schedule;
mod preview_uploader;
mod rate_controller;
mod rtc;
mod screen_capture;
mod screenshare;
mod self_view;
mod share;
mod share_settings;
mod speaking;
pub mod stats;
mod stream_previews;
mod switches;
pub mod types;
mod video;
mod viewers;

pub use audio_settings::{AudioSettings, DeviceSettings};
pub use call::{
    CallEvent, CallState, Sharing, SpeakingState, StreamFrameChanged, StreamStatsState, VoiceCall,
    Watching,
};
pub use denoise::NoiseSuppression;
pub use devices::AudioDevices;
pub use forward::Frame;
#[cfg(test)]
pub(crate) use mic_test::MicMeterFrame;
pub use mic_test::MicTest;
pub(crate) use mic_test::MicTrace;
pub use muted_voice::MutedVoiceLevel;
pub use nv12_frame::Nv12Frame;
#[cfg(test)]
pub(crate) use nv12_frame::nv12_to_bgra;
pub use playback::UserAudio;
#[cfg(test)]
pub(crate) use screen_capture::{CpuConverter, PixelFormat, RgbImage};
pub use screenshare::LiveStream;
pub use self_view::SelfView;
pub use share_settings::{Encoder, FrameRate, Resolution, StreamQuality};
pub use stream_previews::StreamPreviews;
pub use switches::{DeafenHold, VoiceSwitches};
pub use types::{Colorimetry, DmaBufFrame, DmaBufPlane, ParticipantIdentity};
pub use viewers::StreamViewer;
