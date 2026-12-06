//! Linear BGRX frames in DMA-BUFs, as a screen capturer hands them out, made
//! from memfds through /dev/udmabuf.

use std::fs::File;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::FileExt;

use webrtc_sys::vaapi_capture::RgbDmaBuf;

/// `DRM_FORMAT_XRGB8888`: B, G, R, X bytes in memory, libyuv's ARGB.
pub const XRGB8888: u32 = u32::from_le_bytes(*b"XR24");
pub const MOD_LINEAR: u64 = 0;

/// `UDMABUF_CREATE`: `_IOW('u', 0x42, struct udmabuf_create)`.
const UDMABUF_CREATE: libc::c_ulong =
    (1 << 30) | (24 << 16) | ((b'u' as libc::c_ulong) << 8) | 0x42;
const UDMABUF_FLAGS_CLOEXEC: u32 = 1;

#[repr(C)]
struct UdmabufCreate {
    memfd: u32,
    flags: u32,
    offset: u64,
    size: u64,
}

pub struct RgbFrame {
    pub width: u32,
    pub height: u32,
    pub pitch: u32,
    memory: File,
    dmabuf: OwnedFd,
}

impl RgbFrame {
    /// `None` when /dev/udmabuf is missing or not ours to open.
    pub fn new(width: u32, height: u32) -> Option<Self> {
        let device = File::options()
            .read(true)
            .write(true)
            .open("/dev/udmabuf")
            .ok()?;
        let pitch = width * 4;
        let page = 4096;
        let size = (u64::from(pitch) * u64::from(height)).next_multiple_of(page);

        // SAFETY: plain syscalls; every fd they return is owned at once.
        unsafe {
            let fd = libc::memfd_create(c"lemon-capture".as_ptr(), libc::MFD_ALLOW_SEALING);
            assert!(fd >= 0, "memfd_create failed");
            let memory = File::from_raw_fd(fd);
            memory.set_len(size).unwrap();
            // udmabuf takes only memfds that cannot shrink under it.
            assert_eq!(libc::fcntl(fd, libc::F_ADD_SEALS, libc::F_SEAL_SHRINK), 0);
            let create = UdmabufCreate {
                memfd: fd as u32,
                flags: UDMABUF_FLAGS_CLOEXEC,
                offset: 0,
                size,
            };
            let dmabuf = libc::ioctl(device.as_raw_fd(), UDMABUF_CREATE, &create);
            assert!(dmabuf >= 0, "UDMABUF_CREATE failed");
            Some(Self {
                width,
                height,
                pitch,
                memory,
                dmabuf: OwnedFd::from_raw_fd(dmabuf),
            })
        }
    }

    /// Writes BGRX rows of `pitch` bytes into the buffer.
    pub fn write(&self, pixels: &[u8]) {
        assert_eq!(pixels.len(), (self.pitch * self.height) as usize);
        self.memory.write_all_at(pixels, 0).unwrap();
    }

    /// The frame as a capturer describes it; valid while `self` lives.
    pub fn describe(&self) -> RgbDmaBuf {
        RgbDmaBuf {
            width: self.width as i32,
            height: self.height as i32,
            drm_format: XRGB8888,
            modifier: MOD_LINEAR,
            fd: self.dmabuf.as_raw_fd(),
            offset: 0,
            pitch: self.pitch,
        }
    }
}
