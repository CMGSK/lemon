//! Decoded frames in NV12, the layout the stream surface samples.

use std::sync::{Arc, OnceLock};

use gpui_kit::RenderImage;
use gstreamer as gst;
use gstreamer_video as gst_video;

use super::types::{Colorimetry, DmaBufFrame};
use super::video::DecodedVideoFrame;

/// Owned NV12 frame in system memory (tightly or strided).
pub struct CpuNv12 {
    pub stride_y: u32,
    pub stride_uv: u32,
    pub y: Vec<u8>,
    pub uv: Vec<u8>,
}

/// A decoded frame in NV12: still in video memory as zero-copy DMA-BUFs when
/// the GPU decoded it, else in system memory.
pub struct Nv12Frame {
    width: u32,
    height: u32,
    colorimetry: Colorimetry,
    pts_ns: Option<u64>,
    /// Keeps the GStreamer DMA-BUF fds alive until this frame is dropped.
    sample: Option<gst::Sample>,
    dmabuf: Option<DmaBufFrame>,
    /// System-memory NV12 samples (lazily mapped from `sample` if needed).
    cpu: OnceLock<CpuNv12>,
}

impl Nv12Frame {
    pub(super) fn from_decoded(frame: DecodedVideoFrame) -> Self {
        let cpu = OnceLock::new();
        // If decoded directly to system memory NV12, copy planes out eagerly
        // so the GStreamer buffer returns to its pool immediately.
        let sample = if frame.dmabuf.is_some() {
            Some(frame.sample)
        } else {
            if let Some(mapped) = extract_cpu_nv12(&frame.sample, frame.width, frame.height) {
                let _ = cpu.set(mapped);
            }
            None
        };
        Self {
            width: frame.width,
            height: frame.height,
            colorimetry: frame.colorimetry,
            pts_ns: frame.pts_ns,
            sample,
            dmabuf: frame.dmabuf,
            cpu,
        }
    }

    #[cfg(test)]
    pub fn from_cpu_nv12(
        width: u32,
        height: u32,
        y: Vec<u8>,
        stride_y: u32,
        uv: Vec<u8>,
        stride_uv: u32,
    ) -> Self {
        let cpu = OnceLock::new();
        let _ = cpu.set(CpuNv12 {
            stride_y,
            stride_uv,
            y,
            uv,
        });
        Self {
            width,
            height,
            colorimetry: Colorimetry::BT601_LIMITED,
            pts_ns: None,
            sample: None,
            dmabuf: None,
            cpu,
        }
    }

    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub fn colorimetry(&self) -> Colorimetry {
        self.colorimetry
    }

    /// Media timestamp in nanoseconds (from the 90 kHz RTP clock), if present.
    pub fn pts_ns(&self) -> Option<u64> {
        self.pts_ns
    }

    /// The frame's planes in video memory. Their fds close with the frame.
    pub fn dmabuf(&self) -> Option<&DmaBufFrame> {
        self.dmabuf.as_ref()
    }

    /// Luma, then interleaved chroma, each with its row stride in bytes.
    pub fn planes(&self) -> [(&[u8], u32); 2] {
        let cpu = self.cpu();
        [(&cpu.y, cpu.stride_y), (&cpu.uv, cpu.stride_uv)]
    }

    fn cpu(&self) -> &CpuNv12 {
        self.cpu.get_or_init(|| {
            self.sample
                .as_ref()
                .and_then(|s| extract_cpu_nv12(s, self.width, self.height))
                .unwrap_or_else(|| CpuNv12 {
                    stride_y: self.width,
                    stride_uv: self.width.next_multiple_of(2),
                    y: vec![16; (self.width * self.height) as usize],
                    uv: vec![
                        128;
                        (self.width.next_multiple_of(2) * self.height.div_ceil(2)) as usize
                    ],
                })
        })
    }

    /// For windows that cannot host the stream surface (GPUI stores `RenderImage` as BGRA).
    pub fn to_render_image(&self) -> Arc<RenderImage> {
        let (width, height) = self.size();
        let [(y, stride_y), (uv, stride_uv)] = self.planes();
        let mut pixels = image::RgbaImage::new(width, height);
        nv12_to_bgra(
            y,
            stride_y as usize,
            uv,
            stride_uv as usize,
            &mut pixels,
            width as usize,
            height as usize,
            self.colorimetry,
        );
        Arc::new(RenderImage::new([image::Frame::new(pixels)]))
    }
}

fn extract_cpu_nv12(sample: &gst::Sample, width: u32, height: u32) -> Option<CpuNv12> {
    let buf = sample.buffer()?;
    let meta = buf.meta::<gst_video::VideoMeta>();
    let (off_y, off_uv, stride_y, stride_uv) = if let Some(meta) = meta {
        let offs = meta.offset();
        let strides = meta.stride();
        if offs.len() < 2 || strides.len() < 2 {
            return None;
        }
        (
            offs[0],
            offs[1],
            u32::try_from(strides[0]).ok()?,
            u32::try_from(strides[1]).ok()?,
        )
    } else {
        (
            0,
            width.checked_mul(height)? as usize,
            width,
            width.next_multiple_of(2),
        )
    };
    if stride_y < width || stride_uv < width.next_multiple_of(2) {
        return None;
    }
    let map = buf.map_readable().ok()?;
    let slice = map.as_slice();
    let y_len = stride_y as usize * height as usize;
    let uv_len = stride_uv as usize * height.div_ceil(2) as usize;
    let y = slice.get(off_y..off_y.checked_add(y_len)?)?.to_vec();
    let uv = slice.get(off_uv..off_uv.checked_add(uv_len)?)?.to_vec();
    Some(CpuNv12 {
        stride_y,
        stride_uv,
        y,
        uv,
    })
}

/// Pure-Rust NV12 → BGRA conversion honoring the frame's colorimetry matrix and range.
/// Processes 2×2 blocks at a time so chroma terms (`rv*v`, `gu*u+gv*v`, `bu*u`)
/// are computed once per 4 pixels instead of 4 times, with slice chunks that
/// eliminate bounds checks and allow LLVM auto-vectorization.
#[allow(clippy::too_many_arguments)]
pub(crate) fn nv12_to_bgra(
    y_plane: &[u8],
    stride_y: usize,
    uv_plane: &[u8],
    stride_uv: usize,
    bgra: &mut [u8],
    width: usize,
    height: usize,
    colorimetry: Colorimetry,
) {
    let [y_off_f, y_scale_f, rv_f, gu_f, gv_f, bu_f] = colorimetry.yuv_to_rgb_coeffs();
    let y_off = (y_off_f * 255.0).round() as i32;
    let y_scale = (y_scale_f * 256.0).round() as i32;
    let rv = (rv_f * 256.0).round() as i32;
    let gu = (gu_f * 256.0).round() as i32;
    let gv = (gv_f * 256.0).round() as i32;
    let bu = (bu_f * 256.0).round() as i32;

    let even_w = width & !1;
    let even_h = height & !1;
    let row_out_bytes = width * 4;

    for row in (0..even_h).step_by(2) {
        let y_row0 = &y_plane[row * stride_y..row * stride_y + even_w];
        let y_row1 = &y_plane[(row + 1) * stride_y..(row + 1) * stride_y + even_w];
        let uv_row = &uv_plane[(row / 2) * stride_uv..(row / 2) * stride_uv + even_w];
        let (out_row0, out_row1) =
            bgra[row * row_out_bytes..(row + 2) * row_out_bytes].split_at_mut(row_out_bytes);

        let (y0_pairs, _) = y_row0.as_chunks::<2>();
        let (y1_pairs, _) = y_row1.as_chunks::<2>();
        let (uv_pairs, _) = uv_row.as_chunks::<2>();
        let (o0_pairs, _) = out_row0[..even_w * 4].as_chunks_mut::<8>();
        let (o1_pairs, _) = out_row1[..even_w * 4].as_chunks_mut::<8>();

        for ((((&[y00, y01], &[y10, y11]), &[u_raw, v_raw]), o0), o1) in y0_pairs
            .iter()
            .zip(y1_pairs)
            .zip(uv_pairs)
            .zip(o0_pairs)
            .zip(o1_pairs)
        {
            let u = i32::from(u_raw) - 128;
            let v = i32::from(v_raw) - 128;
            let cr = rv * v + 128;
            let cg = -gu * u - gv * v + 128;
            let cb = bu * u + 128;

            let l00 = (i32::from(y00) - y_off).max(0) * y_scale;
            o0[0] = ((l00 + cb) >> 8).clamp(0, 255) as u8;
            o0[1] = ((l00 + cg) >> 8).clamp(0, 255) as u8;
            o0[2] = ((l00 + cr) >> 8).clamp(0, 255) as u8;
            o0[3] = 255;

            let l01 = (i32::from(y01) - y_off).max(0) * y_scale;
            o0[4] = ((l01 + cb) >> 8).clamp(0, 255) as u8;
            o0[5] = ((l01 + cg) >> 8).clamp(0, 255) as u8;
            o0[6] = ((l01 + cr) >> 8).clamp(0, 255) as u8;
            o0[7] = 255;

            let l10 = (i32::from(y10) - y_off).max(0) * y_scale;
            o1[0] = ((l10 + cb) >> 8).clamp(0, 255) as u8;
            o1[1] = ((l10 + cg) >> 8).clamp(0, 255) as u8;
            o1[2] = ((l10 + cr) >> 8).clamp(0, 255) as u8;
            o1[3] = 255;

            let l11 = (i32::from(y11) - y_off).max(0) * y_scale;
            o1[4] = ((l11 + cb) >> 8).clamp(0, 255) as u8;
            o1[5] = ((l11 + cg) >> 8).clamp(0, 255) as u8;
            o1[6] = ((l11 + cr) >> 8).clamp(0, 255) as u8;
            o1[7] = 255;
        }

        if even_w < width {
            let col = even_w;
            let uv_idx = (col / 2) * 2;
            let u = i32::from(uv_plane[(row / 2) * stride_uv + uv_idx]) - 128;
            let v = i32::from(uv_plane[(row / 2) * stride_uv + uv_idx + 1]) - 128;
            let cr = rv * v + 128;
            let cg = -gu * u - gv * v + 128;
            let cb = bu * u + 128;
            for (r_off, out_row) in [(0usize, out_row0), (1usize, out_row1)] {
                let y =
                    (i32::from(y_plane[(row + r_off) * stride_y + col]) - y_off).max(0) * y_scale;
                let dst = &mut out_row[col * 4..col * 4 + 4];
                dst[0] = ((y + cb) >> 8).clamp(0, 255) as u8;
                dst[1] = ((y + cg) >> 8).clamp(0, 255) as u8;
                dst[2] = ((y + cr) >> 8).clamp(0, 255) as u8;
                dst[3] = 255;
            }
        }
    }

    if even_h < height {
        let row = even_h;
        let y_row = &y_plane[row * stride_y..row * stride_y + width];
        let uv_row = &uv_plane[(row / 2) * stride_uv..];
        let out_row = &mut bgra[row * row_out_bytes..(row + 1) * row_out_bytes];
        for col in 0..width {
            let y = (i32::from(y_row[col]) - y_off).max(0) * y_scale;
            let uv_idx = (col / 2) * 2;
            let u = i32::from(uv_row[uv_idx]) - 128;
            let v = i32::from(uv_row[uv_idx + 1]) - 128;
            let dst = &mut out_row[col * 4..col * 4 + 4];
            dst[0] = ((y + bu * u + 128) >> 8).clamp(0, 255) as u8;
            dst[1] = ((y - gu * u - gv * v + 128) >> 8).clamp(0, 255) as u8;
            dst[2] = ((y + rv * v + 128) >> 8).clamp(0, 255) as u8;
            dst[3] = 255;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn red_nv12_converts_to_bgra_red() {
        let frame = Nv12Frame::from_cpu_nv12(4, 2, vec![81; 8], 4, vec![90, 240, 90, 240], 4);
        let img = frame.to_render_image();
        let bgra = img.as_bytes(0).unwrap();
        assert_eq!(bgra.len(), 4 * 2 * 4);
        let (pixels, _) = bgra.as_chunks::<4>();
        for &pixel in pixels {
            assert!(pixel[0] <= 2, "B={}", pixel[0]);
            assert!(pixel[1] <= 2, "G={}", pixel[1]);
            assert!(pixel[2] >= 252, "R={}", pixel[2]);
            assert_eq!(pixel[3], 255);
        }
    }
}
