//! Screen capture through the desktop portal and PipeWire, VA-API video
//! encoding and decoding through GStreamer, and the frame types between them.
//! Knows nothing about calls, chat state or rendering.

#[cfg(test)]
mod bench;
mod frame;
mod frame_pixels;
mod nv12_frame;
mod screen_capture;
mod share_settings;
mod video;

pub use frame::{Colorimetry, DmaBufFrame, DmaBufPlane, VideoResolution};
pub use frame_pixels::PreviewConverter;
pub use nv12_frame::Nv12Frame;
pub use screen_capture::{
    CaptureEvent, LocalVideoSource, PreviewFrame, PreviewFrames, ScreenCapture,
};
pub use share_settings::{Encoder, FrameRate, Resolution, ShareSettings, StreamQuality};
pub use video::{VideoDecoder, VideoEncoder, is_keyframe};

pub mod preview_image;
