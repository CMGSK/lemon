//! Validate per-plane layout before exporting descriptors from a decoded sample.
use std::time::{Duration, Instant};

use crate::voice::types::{DmaBufFrame, DmaBufPlane};
use gstreamer as gst;
use gstreamer_allocators as gst_alloc;
use gstreamer_video as gst_video;

impl DmaBufFrame {
    /// VA-API can return a recycled surface before decoding has overwritten
    /// its previous contents. Vulkan imports don't wait on implicit DMA-BUF
    /// fences. POLLIN signals that the producer has finished writing.
    pub(in crate::voice) fn wait_readable(&self, timeout: Duration) -> bool {
        let start = Instant::now();
        let [y, uv] = &self.planes;
        let ready = |fd| {
            let mut entry = libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            };
            let remaining = timeout.saturating_sub(start.elapsed());
            let millis = i32::try_from(remaining.as_millis()).unwrap_or(i32::MAX);
            // SAFETY: entry is one writable pollfd and the sample owns the fd.
            let count = unsafe { libc::poll(&mut entry, 1, millis) };
            count == 1 && entry.revents == libc::POLLIN
        };
        ready(y.fd) && (uv.fd == y.fd || ready(uv.fd))
    }
}

pub(super) fn parse_drm_modifier(structure: &gst::StructureRef) -> Option<u64> {
    match structure.get::<&str>("drm-format").ok() {
        Some("NV12") | None => Some(0),
        Some(fmt) => {
            let hex = fmt.strip_prefix("NV12:")?;
            u64::from_str_radix(hex.trim_start_matches("0x"), 16).ok()
        }
    }
}

pub(super) fn extract_dmabuf_frame(
    sample: &gst::Sample,
    modifier: u64,
    width: u32,
    height: u32,
) -> Option<DmaBufFrame> {
    let buf = sample.buffer()?;
    // Plane offsets are buffer-relative, even when the planes use different
    // descriptors. Reject negative strides and spans crossing a memory block.
    let meta = buf.meta::<gst_video::VideoMeta>()?;
    let plane = |index: usize, row_bytes: u32, rows: u32| -> Option<DmaBufPlane> {
        let start = *meta.offset().get(index)?;
        let pitch = u32::try_from(*meta.stride().get(index)?).ok()?;
        let size = plane_size(pitch, row_bytes, rows)?;
        let (blocks, skip) = buf.find_memory(start..start.checked_add(size)?)?;
        if blocks.len() != 1 {
            return None;
        }
        let memory = buf.peek_memory(blocks.start);
        let fd = memory
            .downcast_memory_ref::<gst_alloc::DmaBufMemory>()?
            .fd();
        Some(DmaBufPlane {
            fd,
            offset: u32::try_from(memory.offset().checked_add(skip)?).ok()?,
            pitch,
            modifier,
        })
    };
    Some(DmaBufFrame {
        width: i32::try_from(width).ok()?,
        height: i32::try_from(height).ok()?,
        planes: [
            plane(0, width, height)?,
            plane(1, width.next_multiple_of(2), height.div_ceil(2))?,
        ],
    })
}

fn plane_size(pitch: u32, row_bytes: u32, rows: u32) -> Option<usize> {
    if pitch < row_bytes || row_bytes == 0 {
        return None;
    }
    let span = pitch
        .checked_mul(rows.checked_sub(1)?)?
        .checked_add(row_bytes)?;
    Some(span as usize)
}

#[test]
fn rejects_bad_plane_layouts() {
    assert_eq!(plane_size(8, 6, 3), Some(22));
    assert_eq!(plane_size(3, 4, 3), None);
    assert_eq!(plane_size(8, 6, 0), None);
    assert_eq!(plane_size(u32::MAX, 6, 2), None);
}
