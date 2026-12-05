//! Voice channels, from joining one through the gateway to watching the
//! screen shares in it, or sharing our own.
//!
//! - `call`: the call as the UI sees it, a gpui entity from join to leave.
//! - `connection`: the LiveKit room, the microphone and everyone's audio.
//! - `screenshare`: who is sharing, and following the share being watched.
//! - `speaking`: who is talking, measured on this client.
//! - `forward`: decoding the watched share into frames and stats.
//! - [`stats`]: turning WebRTC stats into the numbers shown for nerds.

mod audio;
mod call;
mod connection;
mod desktop_audio;
mod forward;
#[cfg(test)]
mod live_tests;
mod playback;
mod screen_capture;
mod screenshare;
mod share;
mod share_settings;
mod speaking;
pub mod stats;

pub use call::{CallEvent, CallState, Sharing, VoiceCall, Watching};
pub use screenshare::LiveStream;
pub use share_settings::{Encoder, FrameRate, Resolution, ShareSettings};
