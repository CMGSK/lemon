//! Decoded frames in NV12, the layout the stream surface samples.

#[cfg(test)]
use std::sync::Arc;
use std::sync::OnceLock;

#[cfg(test)]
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
        // Keep the GStreamer sample alive so both zero-copy DMA-BUF imports
        // and system-memory NV12 uploads (`with_planes`) read straight from
        // the buffer without allocating or copying 3-5.5 MB on the decode thread.
        // `Gate` bounds live frames to <= 2, so pool buffers return promptly.
        Self {
            width: frame.width,
            height: frame.height,
            colorimetry: frame.colorimetry,
            pts_ns: frame.pts_ns,
            sample: Some(frame.sample),
            dmabuf: frame.dmabuf,
            cpu: OnceLock::new(),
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
    #[cfg(test)]
    pub fn planes(&self) -> [(&[u8], u32); 2] {
        let cpu = self.cpu();
        [(&cpu.y, cpu.stride_y), (&cpu.uv, cpu.stride_uv)]
    }

    /// Borrows luma and interleaved chroma planes directly from the underlying
    /// `gst::Sample` (zero heap allocation, zero memcpy) when available,
    /// falling back to owned `CpuNv12` otherwise.
    pub fn with_planes<R>(&self, f: impl FnOnce([(&[u8], u32); 2]) -> R) -> R {
        if let Some(cpu) = self.cpu.get() {
            return f([(&cpu.y, cpu.stride_y), (&cpu.uv, cpu.stride_uv)]);
        }
        let mut f = Some(f);
        if let Some(sample) = &self.sample
            && let Some(out) = map_sample_planes(sample, self.width, self.height, |planes| {
                f.take().unwrap()(planes)
            })
        {
            return out;
        }
        let cpu = self.cpu();
        f.take().unwrap()([(&cpu.y, cpu.stride_y), (&cpu.uv, cpu.stride_uv)])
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

    /// Writes straight-alpha BGRA pixels into `dst` (reusing its allocation)
    /// and returns `(width, height)`.
    pub fn write_bgra_into(&self, dst: &mut Vec<u8>) -> (u32, u32) {
        let (width, height) = self.size();
        dst.resize((width as usize) * (height as usize) * 4, 0);
        self.with_planes(|[(y, stride_y), (uv, stride_uv)]| {
            nv12_to_bgra(
                y,
                stride_y as usize,
                uv,
                stride_uv as usize,
                dst,
                width as usize,
                height as usize,
                self.colorimetry,
            );
        });
        (width, height)
    }

    #[cfg(test)]
    pub fn to_render_image(&self) -> Arc<RenderImage> {
        let mut pixels = Vec::new();
        let (width, height) = self.write_bgra_into(&mut pixels);
        let image = image::RgbaImage::from_raw(width, height, pixels)
            .expect("write_bgra_into matches width * height * 4");
        Arc::new(RenderImage::new([image::Frame::new(image)]))
    }
}

fn sample_nv12_layout(
    buf: &gst::BufferRef,
    width: u32,
    height: u32,
) -> Option<(usize, usize, u32, u32, usize, usize)> {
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
    let y_len = stride_y as usize * height as usize;
    let uv_len = stride_uv as usize * height.div_ceil(2) as usize;
    Some((off_y, off_uv, stride_y, stride_uv, y_len, uv_len))
}

fn map_sample_planes<R>(
    sample: &gst::Sample,
    width: u32,
    height: u32,
    f: impl FnOnce([(&[u8], u32); 2]) -> R,
) -> Option<R> {
    let buf = sample.buffer()?;
    let (off_y, off_uv, stride_y, stride_uv, y_len, uv_len) =
        sample_nv12_layout(buf, width, height)?;
    let map = buf.map_readable().ok()?;
    let slice = map.as_slice();
    let y = slice.get(off_y..off_y.checked_add(y_len)?)?;
    let uv = slice.get(off_uv..off_uv.checked_add(uv_len)?)?;
    Some(f([(y, stride_y), (uv, stride_uv)]))
}

fn extract_cpu_nv12(sample: &gst::Sample, width: u32, height: u32) -> Option<CpuNv12> {
    map_sample_planes(sample, width, height, |[(y, stride_y), (uv, stride_uv)]| {
        CpuNv12 {
            stride_y,
            stride_uv,
            y: y.to_vec(),
            uv: uv.to_vec(),
        }
    })
}

/// Pure-Rust NV12 → BGRA conversion honoring the frame's colorimetry matrix and range.
/// Processes 2×2 blocks at a time so chroma terms (`rv*v`, `gu*u+gv*v`, `bu*u`)
/// are computed once per 4 pixels instead of 4 times, with slice chunks that
/// eliminate bounds checks and allow LLVM auto-vectorization.
/// Converts NV12 planes to straight-alpha BGRA, dispatching to AVX-512BW
/// (64 px/iter) or AVX2 (32 px/iter) at runtime on x86-64, with a scalar
/// fallback for tail pixels and other architectures.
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
    #[cfg(target_arch = "x86_64")]
    {
        if std::arch::is_x86_feature_detected!("avx512bw")
            && std::arch::is_x86_feature_detected!("avx512f")
        {
            // SAFETY: CPU feature detection confirmed AVX-512F + AVX-512BW.
            unsafe {
                nv12_to_bgra_avx512(
                    y_plane,
                    stride_y,
                    uv_plane,
                    stride_uv,
                    bgra,
                    width,
                    height,
                    colorimetry,
                );
            }
            return;
        }
        if std::arch::is_x86_feature_detected!("avx2") {
            // SAFETY: CPU feature detection confirmed AVX2.
            unsafe {
                nv12_to_bgra_avx2(
                    y_plane,
                    stride_y,
                    uv_plane,
                    stride_uv,
                    bgra,
                    width,
                    height,
                    colorimetry,
                );
            }
            return;
        }
    }
    nv12_to_bgra_scalar(
        y_plane,
        stride_y,
        uv_plane,
        stride_uv,
        bgra,
        width,
        height,
        colorimetry,
    );
}

#[allow(clippy::too_many_arguments)]
fn nv12_to_bgra_scalar(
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

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[allow(clippy::too_many_arguments)]
unsafe fn nv12_to_bgra_avx2(
    y_plane: &[u8],
    stride_y: usize,
    uv_plane: &[u8],
    stride_uv: usize,
    bgra: &mut [u8],
    width: usize,
    height: usize,
    colorimetry: Colorimetry,
) {
    use std::arch::x86_64::*;

    let [y_off_f, y_scale_f, rv_f, gu_f, gv_f, bu_f] = colorimetry.yuv_to_rgb_coeffs();
    let c_yoff = _mm256_set1_epi16((y_off_f * 255.0).round() as i16);
    let c_yscale = _mm256_set1_epi16((y_scale_f * 1024.0).round() as i16);
    let c_rv = _mm256_set1_epi16((rv_f * 1024.0).round() as i16);
    let c_gu = _mm256_set1_epi16((gu_f * 1024.0).round() as i16);
    let c_gv = _mm256_set1_epi16((gv_f * 1024.0).round() as i16);
    let c_bu = _mm256_set1_epi16((bu_f * 1024.0).round() as i16);
    let c128 = _mm256_set1_epi16(128);
    let zero = _mm256_setzero_si256();
    let alpha = _mm256_set1_epi8(-1);
    let shuf_u = _mm_setr_epi8(0, 0, 2, 2, 4, 4, 6, 6, 8, 8, 10, 10, 12, 12, 14, 14);
    let shuf_v = _mm_setr_epi8(1, 1, 3, 3, 5, 5, 7, 7, 9, 9, 11, 11, 13, 13, 15, 15);

    let simd_w = width & !15;
    let even_h = height & !1;
    let row_out_bytes = width * 4;

    for row in (0..even_h).step_by(2) {
        let y0_row = &y_plane[row * stride_y..row * stride_y + width];
        let y1_row = &y_plane[(row + 1) * stride_y..(row + 1) * stride_y + width];
        let uv_row = &uv_plane[(row / 2) * stride_uv..];
        let (out0_row, out1_row) =
            bgra[row * row_out_bytes..(row + 2) * row_out_bytes].split_at_mut(row_out_bytes);

        let mut col = 0;
        while col < simd_w {
            unsafe {
                let uv = _mm_loadu_si128(uv_row.as_ptr().add(col) as *const __m128i);
                let u_s6 = _mm256_slli_epi16(
                    _mm256_sub_epi16(_mm256_cvtepu8_epi16(_mm_shuffle_epi8(uv, shuf_u)), c128),
                    6,
                );
                let v_s6 = _mm256_slli_epi16(
                    _mm256_sub_epi16(_mm256_cvtepu8_epi16(_mm_shuffle_epi8(uv, shuf_v)), c128),
                    6,
                );
                let cr = _mm256_mulhi_epi16(v_s6, c_rv);
                let cg = _mm256_sub_epi16(
                    _mm256_sub_epi16(zero, _mm256_mulhi_epi16(u_s6, c_gu)),
                    _mm256_mulhi_epi16(v_s6, c_gv),
                );
                let cb = _mm256_mulhi_epi16(u_s6, c_bu);

                for (y_ptr, out_ptr) in [
                    (y0_row.as_ptr().add(col), out0_row.as_mut_ptr().add(col * 4)),
                    (y1_row.as_ptr().add(col), out1_row.as_mut_ptr().add(col * 4)),
                ] {
                    let y16 = _mm256_max_epi16(
                        _mm256_sub_epi16(
                            _mm256_cvtepu8_epi16(_mm_loadu_si128(y_ptr as *const __m128i)),
                            c_yoff,
                        ),
                        zero,
                    );
                    let l = _mm256_mulhi_epi16(_mm256_slli_epi16(y16, 6), c_yscale);
                    let b8 = _mm256_packus_epi16(_mm256_add_epi16(l, cb), zero);
                    let g8 = _mm256_packus_epi16(_mm256_add_epi16(l, cg), zero);
                    let r8 = _mm256_packus_epi16(_mm256_add_epi16(l, cr), zero);
                    let bg = _mm256_unpacklo_epi8(b8, g8);
                    let ra = _mm256_unpacklo_epi8(r8, alpha);
                    let lo = _mm256_unpacklo_epi16(bg, ra);
                    let hi = _mm256_unpackhi_epi16(bg, ra);
                    _mm256_storeu_si256(
                        out_ptr as *mut __m256i,
                        _mm256_permute2x128_si256::<0x20>(lo, hi),
                    );
                    _mm256_storeu_si256(
                        out_ptr.add(32) as *mut __m256i,
                        _mm256_permute2x128_si256::<0x31>(lo, hi),
                    );
                }
            }
            col += 16;
        }

        if simd_w < width {
            nv12_to_bgra_tail_pair(
                &y0_row[simd_w..],
                &y1_row[simd_w..],
                &uv_row[simd_w..],
                &mut out0_row[simd_w * 4..],
                &mut out1_row[simd_w * 4..],
                colorimetry,
            );
        }
    }

    if even_h < height {
        nv12_to_bgra_scalar(
            &y_plane[even_h * stride_y..],
            stride_y,
            &uv_plane[(even_h / 2) * stride_uv..],
            stride_uv,
            &mut bgra[even_h * row_out_bytes..],
            width,
            1,
            colorimetry,
        );
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f", enable = "avx512bw")]
#[allow(clippy::too_many_arguments)]
unsafe fn nv12_to_bgra_avx512(
    y_plane: &[u8],
    stride_y: usize,
    uv_plane: &[u8],
    stride_uv: usize,
    bgra: &mut [u8],
    width: usize,
    height: usize,
    colorimetry: Colorimetry,
) {
    use std::arch::x86_64::*;

    let [y_off_f, y_scale_f, rv_f, gu_f, gv_f, bu_f] = colorimetry.yuv_to_rgb_coeffs();
    let c_yoff = _mm512_set1_epi16((y_off_f * 255.0).round() as i16);
    let c_yscale = _mm512_set1_epi16((y_scale_f * 1024.0).round() as i16);
    let c_rv = _mm512_set1_epi16((rv_f * 1024.0).round() as i16);
    let c_gu = _mm512_set1_epi16((gu_f * 1024.0).round() as i16);
    let c_gv = _mm512_set1_epi16((gv_f * 1024.0).round() as i16);
    let c_bu = _mm512_set1_epi16((bu_f * 1024.0).round() as i16);
    let c128 = _mm512_set1_epi16(128);
    let zero = _mm512_setzero_si512();
    let alpha = _mm512_set1_epi8(-1);
    let shuf_u = _mm256_setr_epi8(
        0, 0, 2, 2, 4, 4, 6, 6, 8, 8, 10, 10, 12, 12, 14, 14, 0, 0, 2, 2, 4, 4, 6, 6, 8, 8, 10, 10,
        12, 12, 14, 14,
    );
    let shuf_v = _mm256_setr_epi8(
        1, 1, 3, 3, 5, 5, 7, 7, 9, 9, 11, 11, 13, 13, 15, 15, 1, 1, 3, 3, 5, 5, 7, 7, 9, 9, 11, 11,
        13, 13, 15, 15,
    );
    let perm0 = _mm512_setr_epi64(0, 1, 8, 9, 2, 3, 10, 11);
    let perm1 = _mm512_setr_epi64(4, 5, 12, 13, 6, 7, 14, 15);

    let simd_w = width & !31;
    let even_h = height & !1;
    let row_out_bytes = width * 4;

    for row in (0..even_h).step_by(2) {
        let y0_row = &y_plane[row * stride_y..row * stride_y + width];
        let y1_row = &y_plane[(row + 1) * stride_y..(row + 1) * stride_y + width];
        let uv_row = &uv_plane[(row / 2) * stride_uv..];
        let (out0_row, out1_row) =
            bgra[row * row_out_bytes..(row + 2) * row_out_bytes].split_at_mut(row_out_bytes);

        let mut col = 0;
        while col < simd_w {
            unsafe {
                let uv = _mm256_loadu_si256(uv_row.as_ptr().add(col) as *const __m256i);
                let u_s6 = _mm512_slli_epi16(
                    _mm512_sub_epi16(_mm512_cvtepu8_epi16(_mm256_shuffle_epi8(uv, shuf_u)), c128),
                    6,
                );
                let v_s6 = _mm512_slli_epi16(
                    _mm512_sub_epi16(_mm512_cvtepu8_epi16(_mm256_shuffle_epi8(uv, shuf_v)), c128),
                    6,
                );
                let cr = _mm512_mulhi_epi16(v_s6, c_rv);
                let cg = _mm512_sub_epi16(
                    _mm512_sub_epi16(zero, _mm512_mulhi_epi16(u_s6, c_gu)),
                    _mm512_mulhi_epi16(v_s6, c_gv),
                );
                let cb = _mm512_mulhi_epi16(u_s6, c_bu);

                for (y_ptr, out_ptr) in [
                    (y0_row.as_ptr().add(col), out0_row.as_mut_ptr().add(col * 4)),
                    (y1_row.as_ptr().add(col), out1_row.as_mut_ptr().add(col * 4)),
                ] {
                    let y16 = _mm512_max_epi16(
                        _mm512_sub_epi16(
                            _mm512_cvtepu8_epi16(_mm256_loadu_si256(y_ptr as *const __m256i)),
                            c_yoff,
                        ),
                        zero,
                    );
                    let l = _mm512_mulhi_epi16(_mm512_slli_epi16(y16, 6), c_yscale);
                    let b8 = _mm512_packus_epi16(_mm512_add_epi16(l, cb), zero);
                    let g8 = _mm512_packus_epi16(_mm512_add_epi16(l, cg), zero);
                    let r8 = _mm512_packus_epi16(_mm512_add_epi16(l, cr), zero);
                    let bg = _mm512_unpacklo_epi8(b8, g8);
                    let ra = _mm512_unpacklo_epi8(r8, alpha);
                    let lo = _mm512_unpacklo_epi16(bg, ra);
                    let hi = _mm512_unpackhi_epi16(bg, ra);
                    _mm512_storeu_si512(
                        out_ptr as *mut _,
                        _mm512_permutex2var_epi64(lo, perm0, hi),
                    );
                    _mm512_storeu_si512(
                        out_ptr.add(64) as *mut _,
                        _mm512_permutex2var_epi64(lo, perm1, hi),
                    );
                }
            }
            col += 32;
        }

        if simd_w < width {
            nv12_to_bgra_tail_pair(
                &y0_row[simd_w..],
                &y1_row[simd_w..],
                &uv_row[simd_w..],
                &mut out0_row[simd_w * 4..],
                &mut out1_row[simd_w * 4..],
                colorimetry,
            );
        }
    }

    if even_h < height {
        nv12_to_bgra_scalar(
            &y_plane[even_h * stride_y..],
            stride_y,
            &uv_plane[(even_h / 2) * stride_uv..],
            stride_uv,
            &mut bgra[even_h * row_out_bytes..],
            width,
            1,
            colorimetry,
        );
    }
}

#[cfg(target_arch = "x86_64")]
fn nv12_to_bgra_tail_pair(
    y0: &[u8],
    y1: &[u8],
    uv: &[u8],
    out0: &mut [u8],
    out1: &mut [u8],
    colorimetry: Colorimetry,
) {
    let [y_off_f, y_scale_f, rv_f, gu_f, gv_f, bu_f] = colorimetry.yuv_to_rgb_coeffs();
    let y_off = (y_off_f * 255.0).round() as i32;
    let y_scale = (y_scale_f * 256.0).round() as i32;
    let rv = (rv_f * 256.0).round() as i32;
    let gu = (gu_f * 256.0).round() as i32;
    let gv = (gv_f * 256.0).round() as i32;
    let bu = (bu_f * 256.0).round() as i32;

    for col in 0..y0.len() {
        let uv_idx = (col / 2) * 2;
        let u = i32::from(uv[uv_idx]) - 128;
        let v = i32::from(uv[uv_idx + 1]) - 128;
        let cr = rv * v + 128;
        let cg = -gu * u - gv * v + 128;
        let cb = bu * u + 128;
        for (y_byte, out) in [
            (y0[col], &mut out0[col * 4..col * 4 + 4]),
            (y1[col], &mut out1[col * 4..col * 4 + 4]),
        ] {
            let l = (i32::from(y_byte) - y_off).max(0) * y_scale;
            out[0] = ((l + cb) >> 8).clamp(0, 255) as u8;
            out[1] = ((l + cg) >> 8).clamp(0, 255) as u8;
            out[2] = ((l + cr) >> 8).clamp(0, 255) as u8;
            out[3] = 255;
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

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn simd_matches_scalar_across_widths_and_colorimetries() {
        let (w, h) = (67usize, 5usize);
        let y: Vec<u8> = (0..w * h).map(|i| ((i * 37) % 256) as u8).collect();
        let uv_stride = w.next_multiple_of(2);
        let uv: Vec<u8> = (0..uv_stride * h.div_ceil(2))
            .map(|i| ((i * 53 + 17) % 256) as u8)
            .collect();
        for colorimetry in [
            Colorimetry::default_for_height(480),
            Colorimetry::default_for_height(1080),
        ] {
            let mut ref_bgra = vec![0u8; w * h * 4];
            nv12_to_bgra_scalar(&y, w, &uv, uv_stride, &mut ref_bgra, w, h, colorimetry);

            if std::arch::is_x86_feature_detected!("avx2") {
                let mut avx2 = vec![0u8; w * h * 4];
                unsafe {
                    nv12_to_bgra_avx2(&y, w, &uv, uv_stride, &mut avx2, w, h, colorimetry);
                }
                for (i, (&a, &b)) in avx2.iter().zip(&ref_bgra).enumerate() {
                    assert!(
                        a.abs_diff(b) <= 2,
                        "avx2 mismatch at byte {i}: got {a}, expected {b}"
                    );
                }
            }
            if std::arch::is_x86_feature_detected!("avx512bw")
                && std::arch::is_x86_feature_detected!("avx512f")
            {
                let mut avx512 = vec![0u8; w * h * 4];
                unsafe {
                    nv12_to_bgra_avx512(&y, w, &uv, uv_stride, &mut avx512, w, h, colorimetry);
                }
                for (i, (&a, &b)) in avx512.iter().zip(&ref_bgra).enumerate() {
                    assert!(
                        a.abs_diff(b) <= 2,
                        "avx512 mismatch at byte {i}: got {a}, expected {b}"
                    );
                }
            }
        }
    }

    #[test]
    #[ignore]
    fn nv12_to_bgra_benchmark() {
        use std::time::Instant;
        let (w, h) = (1920usize, 1080usize);
        let y: Vec<u8> = (0..w * h).map(|i| (i % 256) as u8).collect();
        let uv: Vec<u8> = (0..w * (h / 2)).map(|i| ((i * 7) % 256) as u8).collect();
        let mut out = vec![0u8; w * h * 4];
        let colorimetry = Colorimetry::default_for_height(1080);
        let iters = 100usize;

        // Warmup
        nv12_to_bgra_scalar(&y, w, &uv, w, &mut out, w, h, colorimetry);
        let t0 = Instant::now();
        for _ in 0..iters {
            nv12_to_bgra_scalar(&y, w, &uv, w, &mut out, w, h, colorimetry);
            std::hint::black_box(&out);
        }
        let scalar_ms = t0.elapsed().as_secs_f64() * 1e3 / iters as f64;

        #[cfg(target_arch = "x86_64")]
        let avx2_ms = if std::arch::is_x86_feature_detected!("avx2") {
            unsafe { nv12_to_bgra_avx2(&y, w, &uv, w, &mut out, w, h, colorimetry) };
            let t = Instant::now();
            for _ in 0..iters {
                unsafe { nv12_to_bgra_avx2(&y, w, &uv, w, &mut out, w, h, colorimetry) };
                std::hint::black_box(&out);
            }
            Some(t.elapsed().as_secs_f64() * 1e3 / iters as f64)
        } else {
            None
        };

        #[cfg(target_arch = "x86_64")]
        let avx512_ms = if std::arch::is_x86_feature_detected!("avx512bw")
            && std::arch::is_x86_feature_detected!("avx512f")
        {
            unsafe { nv12_to_bgra_avx512(&y, w, &uv, w, &mut out, w, h, colorimetry) };
            let t = Instant::now();
            for _ in 0..iters {
                unsafe { nv12_to_bgra_avx512(&y, w, &uv, w, &mut out, w, h, colorimetry) };
                std::hint::black_box(&out);
            }
            Some(t.elapsed().as_secs_f64() * 1e3 / iters as f64)
        } else {
            None
        };

        println!(
            "BENCH {{\"scalar_ms\":{:.3},\"avx2_ms\":{},\"avx512_ms\":{}}}",
            scalar_ms,
            avx2_ms.map_or("null".into(), |v| format!("{v:.3}")),
            avx512_ms.map_or("null".into(), |v| format!("{v:.3}")),
        );
    }
}
