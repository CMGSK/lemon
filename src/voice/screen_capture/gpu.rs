//! Captured DMA-BUFs converted to NV12 on the GPU. The VA-API encoders take
//! the result as it is; the others download it.

use std::os::fd::RawFd;

use livekit::webrtc::prelude::VideoResolution;
use livekit::webrtc::video_frame::native::{DmaBufPixelFormat, NativeBuffer};
use webrtc_sys::vaapi_capture::{self, Converter, RgbDmaBuf};

use super::cpu::PixelFormat;
use crate::voice::share_settings::Resolution;

/// A captured frame in one plane of a DMA-BUF, valid while the capturer
/// holds the buffer.
pub struct DmaBufImage {
    pub fd: RawFd,
    pub offset: u32,
    pub stride: u32,
    pub width: u32,
    pub height: u32,
    pub format: PixelFormat,
    pub modifier: u64,
}

/// Whether the GPU converts captured frames. `false` when
/// `LK_DISABLE_VAAPI_CAPTURE` is set.
pub fn available() -> bool {
    vaapi_capture::available()
}

pub struct GpuConverter(Converter);

impl GpuConverter {
    pub fn new() -> Option<Self> {
        Converter::new().map(Self)
    }

    /// `image` as NV12 scaled to fit `resolution`. Returns once the GPU has
    /// read `image`, so its buffer may go back to the compositor.
    pub fn convert(&mut self, image: &DmaBufImage, resolution: Resolution) -> Option<NativeBuffer> {
        let frame = RgbDmaBuf {
            width: i32::try_from(image.width).ok()?,
            height: i32::try_from(image.height).ok()?,
            drm_format: drm_format(image.format),
            modifier: image.modifier,
            fd: image.fd,
            offset: image.offset,
            pitch: image.stride,
        };
        let (width, height) = resolution.fit(image.width, image.height);
        let surface = self.0.convert(&frame, width, height)?;
        // The buffer holds the surface on its own.
        Some(NativeBuffer::from_dmabuf(
            surface.luma_fd(),
            VideoResolution { width, height },
            DmaBufPixelFormat::NV12,
        ))
    }
}

/// DRM names the bits of a little-endian word, so its XRGB is B, G, R, X in
/// memory.
fn drm_format(format: PixelFormat) -> u32 {
    let fourcc = match format {
        PixelFormat::Bgrx => b"XR24",
        PixelFormat::Bgra => b"AR24",
        PixelFormat::Rgbx => b"XB24",
        PixelFormat::Rgba => b"AB24",
    };
    u32::from_le_bytes(*fourcc)
}
