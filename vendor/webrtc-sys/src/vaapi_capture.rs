//! Converts captured RGB DMA-BUFs to NV12 on the GPU.
//!
//! A converted [`Surface`] hands its luma fd to `NativeBuffer::from_dmabuf`,
//! which recognises the fd and wraps the surface itself, so the VA-API encoder
//! takes the frame without a copy. Other encoders download it.

use std::os::fd::RawFd;
use std::ptr::NonNull;

/// A captured frame: one plane of 32-bit RGB in a DMA-BUF.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RgbDmaBuf {
    pub width: i32,
    pub height: i32,
    /// `DRM_FORMAT_XRGB8888`, `ARGB8888`, `XBGR8888` or `ABGR8888`.
    pub drm_format: u32,
    /// `DRM_FORMAT_MOD_LINEAR`, a vendor modifier, or `DRM_FORMAT_MOD_INVALID`
    /// for an implicit layout.
    pub modifier: u64,
    pub fd: RawFd,
    pub offset: u32,
    pub pitch: u32,
}

#[repr(C)]
struct RawConverter {
    _opaque: [u8; 0],
}

#[repr(C)]
struct RawSurface {
    _opaque: [u8; 0],
}

#[repr(C)]
struct RawDmaBuf {
    width: i32,
    height: i32,
    planes: [crate::vaapi_dmabuf::DmaBufPlane; 2],
}

#[cfg(lk_vaapi_decoder)]
unsafe extern "C" {
    fn lk_vaapi_convert_probe() -> i32;
    fn lk_vaapi_converter_create() -> *mut RawConverter;
    fn lk_vaapi_converter_destroy(converter: *mut RawConverter);
    fn lk_vaapi_converter_convert(
        converter: *mut RawConverter,
        frame: *const RgbDmaBuf,
        width: i32,
        height: i32,
    ) -> *mut RawSurface;
    fn lk_vaapi_converter_count() -> usize;
    fn lk_vaapi_surface_dmabuf(surface: *const RawSurface) -> *const RawDmaBuf;
    fn lk_vaapi_surface_release(surface: *mut RawSurface);
}

/// Whether the GPU can convert captured frames.
pub fn available() -> bool {
    #[cfg(lk_vaapi_decoder)]
    {
        // SAFETY: probes once under pthread_once.
        unsafe { lk_vaapi_convert_probe() != 0 }
    }
    #[cfg(not(lk_vaapi_decoder))]
    false
}

/// Open converters, for lifecycle tests.
pub fn open_converters() -> usize {
    #[cfg(lk_vaapi_decoder)]
    {
        // SAFETY: reads an atomic counter.
        unsafe { lk_vaapi_converter_count() }
    }
    #[cfg(not(lk_vaapi_decoder))]
    0
}

/// A GPU pass from RGB to NV12, with a pool of surfaces at one output size.
pub struct Converter(NonNull<RawConverter>);

// SAFETY: the converter is used by one thread at a time (`&mut self`), and
// VA-API calls on the shared display are thread-safe.
unsafe impl Send for Converter {}

impl Converter {
    /// `None` when the GPU cannot convert.
    pub fn new() -> Option<Self> {
        #[cfg(lk_vaapi_decoder)]
        {
            // SAFETY: returns an owned converter or NULL.
            NonNull::new(unsafe { lk_vaapi_converter_create() }).map(Self)
        }
        #[cfg(not(lk_vaapi_decoder))]
        None
    }

    /// Converts `frame` to NV12 of `width` x `height`, BT.601 limited range.
    /// Returns once the GPU has read `frame`, so its buffer may be reused.
    pub fn convert(&mut self, frame: &RgbDmaBuf, width: u32, height: u32) -> Option<Surface> {
        #[cfg(lk_vaapi_decoder)]
        {
            let (width, height) = (i32::try_from(width).ok()?, i32::try_from(height).ok()?);
            // SAFETY: the converter is live and `frame` outlives the call; the
            // result is an owned reference or NULL.
            let surface =
                unsafe { lk_vaapi_converter_convert(self.0.as_ptr(), frame, width, height) };
            NonNull::new(surface).map(Surface)
        }
        #[cfg(not(lk_vaapi_decoder))]
        {
            let _ = (frame, width, height);
            None
        }
    }
}

impl Drop for Converter {
    fn drop(&mut self) {
        #[cfg(lk_vaapi_decoder)]
        // SAFETY: owned since `new`; surfaces still out keep their pool.
        unsafe {
            lk_vaapi_converter_destroy(self.0.as_ptr())
        };
    }
}

/// A converted NV12 frame in video memory, with DMA-BUFs.
pub struct Surface(NonNull<RawSurface>);

// SAFETY: a reference to an immutable surface; releasing it is thread-safe.
unsafe impl Send for Surface {}

impl Surface {
    fn dmabuf(&self) -> &RawDmaBuf {
        #[cfg(lk_vaapi_decoder)]
        // SAFETY: converted surfaces always have DMA-BUFs, owned by the
        // surface for as long as this reference lives.
        unsafe {
            &*lk_vaapi_surface_dmabuf(self.0.as_ptr())
        }
        #[cfg(not(lk_vaapi_decoder))]
        unreachable!("no surfaces without VA-API")
    }

    /// The luma plane's DMA-BUF, owned by the surface. A native buffer made
    /// from it holds the surface on its own.
    pub fn luma_fd(&self) -> RawFd {
        self.dmabuf().planes[0].fd
    }

    pub fn size(&self) -> (u32, u32) {
        let dmabuf = self.dmabuf();
        (dmabuf.width as u32, dmabuf.height as u32)
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        #[cfg(lk_vaapi_decoder)]
        // SAFETY: drops the reference `convert` returned.
        unsafe {
            lk_vaapi_surface_release(self.0.as_ptr())
        };
    }
}
