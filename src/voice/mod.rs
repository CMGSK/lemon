//! Voice channels, from joining one through the gateway to watching the
//! screen shares in it.
//!
//! - `call`: the call as the UI sees it, a gpui entity from join to leave.
//! - `connection`: the LiveKit room, the microphone and everyone's audio.
//! - `screenshare`: who is sharing, and following the share being watched.
//! - `speaking`: who is talking, measured on this client.
//! - `forward`: decoding the watched share into frames and stats.
//! - [`stats`]: turning WebRTC stats into the numbers shown for nerds.

mod call;
mod connection;
mod forward;
#[cfg(test)]
mod live_tests;
mod screenshare;
mod speaking;
pub mod stats;

pub use call::{CallEvent, CallState, VoiceCall, Watching};
pub use screenshare::LiveStream;
