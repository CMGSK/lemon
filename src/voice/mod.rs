//! Voice channels, from joining one through the gateway to watching the
//! screen shares in it, or sharing our own.
//!
//! - `call`: the call as the UI sees it, a gpui entity from join to leave.
//! - `connection`: the LiveKit room, the microphone and everyone's audio.
//! - `devices`: the microphones and speakers to choose from.
//! - `input_volume`: how loud others hear our microphone.
//! - `screenshare`: who is sharing, and following the share being watched.
//! - `speaking`: who is talking, measured on this client.
//! - `forward`: decoding the watched share into frames and stats.
//! - `nv12_frame`: a decoded frame, in video memory or copied out of it.
//! - `viewers`: pausing the watched video while no view shows it.
//! - `screen_capture`: our own screen, as frames for the share to publish.
//! - `preview_image` and `preview_uploader`: a still of our share, kept
//!   current for those not watching it.
//! - `stream_previews`: the stills of the others' shares, for their tiles.
//! - `self_view`: our share, moving on our own tile while it is drawn.
//! - `frame_pixels`: a captured frame, scaled down into RGBA or BGRA.
//! - `preview_schedule`: when to next upload or fetch a still.
//! - [`stats`]: turning WebRTC stats into the numbers shown for nerds.

mod audio;
mod call;
mod connection;
pub mod denoise;
mod desktop_audio;
mod devices;
mod forward;
mod frame_pixels;
mod input_volume;
#[cfg(test)]
mod live_tests;
mod nv12_frame;
mod playback;
mod preview_image;
mod preview_schedule;
mod preview_uploader;
mod screen_capture;
mod screenshare;
mod self_view;
mod share;
mod share_settings;
mod share_upload;
mod speaking;
pub mod stats;
mod stream_previews;
mod viewers;
mod webrtc_pipewire;

pub use call::{CallEvent, CallState, Sharing, StreamFrameChanged, VoiceCall, Watching};
pub use devices::AudioDevices;
pub use forward::Frame;
pub use nv12_frame::Nv12Frame;
pub use screenshare::LiveStream;
pub use share_settings::{Encoder, FrameRate, Resolution, ShareSettings};
pub use viewers::StreamViewer;
