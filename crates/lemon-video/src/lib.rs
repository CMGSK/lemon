//! Screen capture through the desktop portal and PipeWire, VA-API video
//! encoding and decoding through GStreamer, and the frame types between them.
//! Knows nothing about calls, chat state or rendering.

#[cfg(test)]
mod bench;
mod capture;
mod codec;
mod frame;
mod preview;
mod settings;

pub use capture::{CaptureEvent, LocalVideoSource, PreviewFrame, PreviewFrames, ScreenCapture};
pub use codec::{VideoDecoder, VideoEncoder, is_keyframe};
pub use frame::{Colorimetry, DmaBufFrame, DmaBufPlane, Nv12Frame, VideoResolution};
pub use preview::{PreviewConverter, preview_jpeg};
pub use settings::{Encoder, FrameRate, Resolution, ShareSettings, StreamQuality};
