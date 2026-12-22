#[cfg(test)]
mod bench;
mod capture;
mod codec;
mod frame;
mod preview;
mod settings;

pub use capture::{
    CaptureEvent, CaptureSource, CaptureSources, CaptureTarget, CapturedFrame, FrameData,
    LocalVideoSource, PreviewFrame, PreviewFrames, ScreenCapture, can_list_sources, end_casts,
    snapshot, sources,
};
#[cfg(target_os = "linux")]
pub use capture::{WindowApp, window_app};
pub use codec::{DecodedVideoFrame, VideoDecoder, VideoEncoder, is_keyframe};
pub use frame::{Colorimetry, DmaBufFrame, DmaBufPlane, Nv12Frame, VideoResolution};
pub use preview::{PreviewConverter, preview_jpeg};
pub use settings::{Encoder, FrameRate, Resolution, ShareSettings, StreamQuality};
