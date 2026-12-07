//! The layout of decoded frames the VA-API decoder leaves in video memory.
//!
//! Such a frame reaches Rust as a native buffer whose only accessor is its
//! luma DMA-BUF fd; [`dmabuf_frame`] maps that fd to both planes' layout.

use std::os::fd::RawFd;

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DmaBufPlane {
    pub fd: RawFd,
    /// `DRM_FORMAT_R8` for luma, `DRM_FORMAT_GR88` for interleaved chroma.
    pub drm_format: u32,
    pub modifier: u64,
    pub offset: u32,
    pub pitch: u32,
}

/// An NV12 frame: luma, then interleaved chroma at half the size.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DmaBufFrame {
    pub width: i32,
    pub height: i32,
    pub planes: [DmaBufPlane; 2],
}

#[cfg(lk_vaapi_decoder)]
unsafe extern "C" {
    fn lk_vaapi_dmabuf_find(fd: RawFd, dmabuf: *mut DmaBufFrame) -> i32;
    fn lk_vaapi_dmabuf_count() -> usize;
    fn lk_vaapi_surface_readbacks() -> usize;
}

/// The layout of the live decoded frame whose luma DMA-BUF is `luma_fd`.
/// Its fds belong to the frame and close when the frame's buffer is dropped,
/// so hold the buffer while using them, or dup them.
pub fn dmabuf_frame(luma_fd: RawFd) -> Option<DmaBufFrame> {
    #[cfg(lk_vaapi_decoder)]
    {
        let mut frame = DmaBufFrame::default();
        // SAFETY: the lookup only copies into `frame`.
        (unsafe { lk_vaapi_dmabuf_find(luma_fd, &mut frame) } != 0).then_some(frame)
    }
    #[cfg(not(lk_vaapi_decoder))]
    {
        let _ = luma_fd;
        None
    }
}

/// Decoded frames alive in video memory, for lifecycle tests.
pub fn live_dmabuf_frames() -> usize {
    #[cfg(lk_vaapi_decoder)]
    {
        // SAFETY: reads a counter under the decoder's lock.
        unsafe { lk_vaapi_dmabuf_count() }
    }
    #[cfg(not(lk_vaapi_decoder))]
    0
}

/// Completed GPU-to-host frame transfers across capture and decoding.
pub fn surface_readbacks() -> usize {
    #[cfg(lk_vaapi_decoder)]
    {
        // SAFETY: reads an atomic counter.
        unsafe { lk_vaapi_surface_readbacks() }
    }
    #[cfg(not(lk_vaapi_decoder))]
    0
}
