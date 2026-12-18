//! Captured RGB in system memory, converted to tightly-packed NV12 (and scaled
//! if needed).

use bytes::Bytes;
use gstreamer as gst;

use crate::voice::share_settings::Resolution;

/// 32-bit RGB pixel formats supported by the screen capturer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PixelFormat {
    Bgrx,
    Bgra,
    Rgbx,
    Rgba,
    Xrgb,
    Argb,
    Xrgb210Le,
    Argb210Le,
    Xbgr210Le,
    Abgr210Le,
}

impl PixelFormat {
    /// 8-bit formats queried against VA-API `vapostproc` DMA-BUF import.
    pub const GPU_ALL: [Self; 4] = [Self::Bgrx, Self::Bgra, Self::Rgbx, Self::Rgba];

    #[inline(always)]
    fn sample(self, row: &[u8], sx: usize) -> (i32, i32, i32) {
        let p = sx * 4;
        match self {
            Self::Bgrx | Self::Bgra => (
                i32::from(row[p + 2]),
                i32::from(row[p + 1]),
                i32::from(row[p]),
            ),
            Self::Rgbx | Self::Rgba => (
                i32::from(row[p]),
                i32::from(row[p + 1]),
                i32::from(row[p + 2]),
            ),
            Self::Xrgb | Self::Argb => (
                i32::from(row[p + 1]),
                i32::from(row[p + 2]),
                i32::from(row[p + 3]),
            ),
            Self::Xrgb210Le | Self::Argb210Le => {
                let w = u32::from_le_bytes([row[p], row[p + 1], row[p + 2], row[p + 3]]);
                (
                    (((w >> 20) & 0x3ff) >> 2) as i32,
                    (((w >> 10) & 0x3ff) >> 2) as i32,
                    ((w & 0x3ff) >> 2) as i32,
                )
            }
            Self::Xbgr210Le | Self::Abgr210Le => {
                let w = u32::from_le_bytes([row[p], row[p + 1], row[p + 2], row[p + 3]]);
                (
                    ((w & 0x3ff) >> 2) as i32,
                    (((w >> 10) & 0x3ff) >> 2) as i32,
                    (((w >> 20) & 0x3ff) >> 2) as i32,
                )
            }
        }
    }
}

/// A captured frame in system memory.
pub struct RgbImage<'a> {
    pub pixels: &'a [u8],
    pub stride: u32,
    pub width: u32,
    pub height: u32,
    pub format: PixelFormat,
}

/// Backing storage of a captured NV12 frame.
#[derive(Debug, Clone)]
pub enum FrameData {
    /// Tightly-packed NV12 (`width * height * 3 / 2` bytes) in system memory,
    /// reference-counted for zero-copy handoff to GStreamer `Buffer::from_slice`.
    Cpu(Bytes),
    /// NV12 frame staying in GPU video memory (`memory:VAMemory`) straight from
    /// `vapostproc`, paired with the owning `gst.va.display.handle` context so
    /// the VA-API encoder binds to the exact same `GstVaDisplay`.
    Gpu {
        sample: gst::Sample,
        va_context: gst::Context,
    },
}

/// Captured NV12 frame, either in GPU video memory or tightly packed in RAM.
#[derive(Debug, Clone)]
pub struct CapturedFrame {
    pub width: u32,
    pub height: u32,
    pub data: FrameData,
}

impl CapturedFrame {
    pub fn va_context(&self) -> Option<&gst::Context> {
        match &self.data {
            FrameData::Gpu { va_context, .. } => Some(va_context),
            FrameData::Cpu(_) => None,
        }
    }

    #[cfg(test)]
    pub fn cpu_nv12(&self) -> Option<&[u8]> {
        match &self.data {
            FrameData::Cpu(nv12) => Some(nv12),
            FrameData::Gpu { .. } => None,
        }
    }
}

#[derive(Default)]
pub struct CpuConverter {
    x_map_dims: (usize, usize),
    x_map: Vec<usize>,
    #[cfg(target_arch = "x86_64")]
    x_map_i32: Vec<i32>,
}

impl CpuConverter {
    /// `image` as tightly-packed NV12, scaled to fit `resolution`. `None` for
    /// an empty or truncated image.
    pub fn convert(&mut self, image: &RgbImage, resolution: Resolution) -> Option<CapturedFrame> {
        let RgbImage {
            pixels,
            stride,
            width,
            height,
            format,
        } = *image;
        let row_bytes = width.checked_mul(4)?;
        if width == 0 || height == 0 || stride < row_bytes {
            return None;
        }
        let rows = (stride as usize).checked_mul(height as usize)?;
        let needed = rows - (stride - row_bytes) as usize;
        if pixels.len() < needed {
            return None;
        }

        let (out_w, out_h) = resolution.fit(width, height);
        let (out_w_us, out_h_us) = (out_w as usize, out_h as usize);
        let (in_w_us, in_h_us) = (width as usize, height as usize);
        let stride_us = stride as usize;

        let y_len = out_w_us * out_h_us;
        let uv_len = out_w_us * (out_h_us / 2);
        let total = y_len + uv_len;
        // Skip zero-initializing the multi-megabyte NV12 frame; every byte is
        // overwritten below (out_w and out_h are guaranteed even by `Resolution::fit`).
        let mut nv12 = Vec::with_capacity(total);
        // SAFETY: `total <= capacity`, and every element in `0..total` is
        // written below before `nv12` is returned.
        #[allow(clippy::uninit_vec)]
        unsafe {
            nv12.set_len(total);
        }
        let (y_dst, uv_dst) = nv12.split_at_mut(y_len);

        if out_w_us == in_w_us && out_h_us == in_h_us {
            match format {
                PixelFormat::Bgrx | PixelFormat::Bgra => convert_unscaled_8bit::<2, 1, 0>(
                    pixels, stride_us, in_h_us, out_w_us, out_h_us, y_dst, uv_dst,
                ),
                PixelFormat::Rgbx | PixelFormat::Rgba => convert_unscaled_8bit::<0, 1, 2>(
                    pixels, stride_us, in_h_us, out_w_us, out_h_us, y_dst, uv_dst,
                ),
                PixelFormat::Xrgb | PixelFormat::Argb => convert_unscaled_8bit::<1, 2, 3>(
                    pixels, stride_us, in_h_us, out_w_us, out_h_us, y_dst, uv_dst,
                ),
                _ => convert_unscaled_generic(
                    pixels, stride_us, in_h_us, out_w_us, out_h_us, format, y_dst, uv_dst,
                ),
            }
        } else {
            if self.x_map_dims != (in_w_us, out_w_us) {
                self.x_map.clear();
                self.x_map
                    .extend((0..out_w_us).map(|x| ((x * in_w_us) / out_w_us) * 4));
                #[cfg(target_arch = "x86_64")]
                {
                    self.x_map_i32.clear();
                    self.x_map_i32
                        .extend(self.x_map.iter().map(|&off| off as i32));
                }
                self.x_map_dims = (in_w_us, out_w_us);
            }
            let x_map = &self.x_map;
            #[cfg(target_arch = "x86_64")]
            let x_map_i32 = &self.x_map_i32;
            match format {
                PixelFormat::Bgrx | PixelFormat::Bgra => convert_scaled_8bit::<2, 1, 0>(
                    pixels,
                    stride_us,
                    in_h_us,
                    out_w_us,
                    out_h_us,
                    x_map,
                    #[cfg(target_arch = "x86_64")]
                    x_map_i32,
                    y_dst,
                    uv_dst,
                ),
                PixelFormat::Rgbx | PixelFormat::Rgba => convert_scaled_8bit::<0, 1, 2>(
                    pixels,
                    stride_us,
                    in_h_us,
                    out_w_us,
                    out_h_us,
                    x_map,
                    #[cfg(target_arch = "x86_64")]
                    x_map_i32,
                    y_dst,
                    uv_dst,
                ),
                PixelFormat::Xrgb | PixelFormat::Argb => convert_scaled_8bit::<1, 2, 3>(
                    pixels,
                    stride_us,
                    in_h_us,
                    out_w_us,
                    out_h_us,
                    x_map,
                    #[cfg(target_arch = "x86_64")]
                    x_map_i32,
                    y_dst,
                    uv_dst,
                ),
                _ => convert_scaled_generic(
                    pixels, stride_us, in_h_us, out_w_us, out_h_us, format, x_map, y_dst, uv_dst,
                ),
            }
        }

        Some(CapturedFrame {
            width: out_w,
            height: out_h,
            data: FrameData::Cpu(Bytes::from(nv12)),
        })
    }
}

/// Monomorphized 1:1 8-bit RGB -> NV12 conversion, dispatching to AVX-512F
/// (32 px/iter) or AVX2 (16 px/iter) at runtime on x86-64.
#[allow(clippy::too_many_arguments)]
fn convert_unscaled_8bit<const R: usize, const G: usize, const B: usize>(
    pixels: &[u8],
    stride_us: usize,
    in_h_us: usize,
    out_w_us: usize,
    out_h_us: usize,
    y_dst: &mut [u8],
    uv_dst: &mut [u8],
) {
    #[cfg(target_arch = "x86_64")]
    {
        if std::arch::is_x86_feature_detected!("avx512f") {
            // SAFETY: CPU feature detection confirmed AVX-512F.
            unsafe {
                convert_unscaled_8bit_avx512::<R, G, B>(
                    pixels, stride_us, in_h_us, out_w_us, out_h_us, y_dst, uv_dst,
                );
            }
            return;
        }
        if std::arch::is_x86_feature_detected!("avx2") {
            // SAFETY: CPU feature detection confirmed AVX2.
            unsafe {
                convert_unscaled_8bit_avx2::<R, G, B>(
                    pixels, stride_us, in_h_us, out_w_us, out_h_us, y_dst, uv_dst,
                );
            }
            return;
        }
    }
    convert_unscaled_8bit_scalar::<R, G, B>(
        pixels, stride_us, in_h_us, out_w_us, out_h_us, y_dst, uv_dst,
    );
}

#[allow(clippy::too_many_arguments)]
fn convert_unscaled_8bit_scalar<const R: usize, const G: usize, const B: usize>(
    pixels: &[u8],
    stride_us: usize,
    in_h_us: usize,
    out_w_us: usize,
    out_h_us: usize,
    y_dst: &mut [u8],
    uv_dst: &mut [u8],
) {
    let row_bytes = out_w_us * 4;
    for dy in (0..out_h_us).step_by(2) {
        let row0 = &pixels[dy * stride_us..dy * stride_us + row_bytes];
        let row1_y = (dy + 1).min(in_h_us - 1);
        let row1 = &pixels[row1_y * stride_us..row1_y * stride_us + row_bytes];
        let (y_out0, y_out1) = y_dst[dy * out_w_us..(dy + 2) * out_w_us].split_at_mut(out_w_us);
        let uv_out = &mut uv_dst[(dy / 2) * out_w_us..(dy / 2 + 1) * out_w_us];

        let (p0_chunks, _) = row0.as_chunks::<8>();
        let (p1_chunks, _) = row1.as_chunks::<8>();
        let (y0_chunks, _) = y_out0.as_chunks_mut::<2>();
        let (y1_chunks, _) = y_out1.as_chunks_mut::<2>();
        let (uv_chunks, _) = uv_out.as_chunks_mut::<2>();

        for ((((p0, p1), y0), y1), uv) in p0_chunks
            .iter()
            .zip(p1_chunks)
            .zip(y0_chunks)
            .zip(y1_chunks)
            .zip(uv_chunks)
        {
            let (r00, g00, b00) = (i32::from(p0[R]), i32::from(p0[G]), i32::from(p0[B]));
            let (r01, g01, b01) = (
                i32::from(p0[4 + R]),
                i32::from(p0[4 + G]),
                i32::from(p0[4 + B]),
            );
            let (r10, g10, b10) = (i32::from(p1[R]), i32::from(p1[G]), i32::from(p1[B]));
            let (r11, g11, b11) = (
                i32::from(p1[4 + R]),
                i32::from(p1[4 + G]),
                i32::from(p1[4 + B]),
            );

            y0[0] = rgb_to_y(r00, g00, b00);
            y0[1] = rgb_to_y(r01, g01, b01);
            y1[0] = rgb_to_y(r10, g10, b10);
            y1[1] = rgb_to_y(r11, g11, b11);

            let r = (r00 + r01 + r10 + r11 + 2) >> 2;
            let g = (g00 + g01 + g10 + g11 + 2) >> 2;
            let b = (b00 + b01 + b10 + b11 + 2) >> 2;
            uv[0] = (((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128).clamp(16, 240) as u8;
            uv[1] = (((112 * r - 94 * g - 18 * b + 128) >> 8) + 128).clamp(16, 240) as u8;
        }
    }
}

/// Monomorphized scaled 8-bit RGB -> NV12 conversion, dispatching to AVX-512F
/// or AVX2 gather loops at runtime on x86-64.
#[allow(clippy::too_many_arguments)]
fn convert_scaled_8bit<const R: usize, const G: usize, const B: usize>(
    pixels: &[u8],
    stride_us: usize,
    in_h_us: usize,
    out_w_us: usize,
    out_h_us: usize,
    x_map: &[usize],
    #[cfg(target_arch = "x86_64")] x_map_i32: &[i32],
    y_dst: &mut [u8],
    uv_dst: &mut [u8],
) {
    #[cfg(target_arch = "x86_64")]
    {
        if std::arch::is_x86_feature_detected!("avx512f") {
            // SAFETY: CPU feature detection confirmed AVX-512F.
            unsafe {
                convert_scaled_8bit_avx512::<R, G, B>(
                    pixels, stride_us, in_h_us, out_w_us, out_h_us, x_map, x_map_i32, y_dst, uv_dst,
                );
            }
            return;
        }
        if std::arch::is_x86_feature_detected!("avx2") {
            // SAFETY: CPU feature detection confirmed AVX2.
            unsafe {
                convert_scaled_8bit_avx2::<R, G, B>(
                    pixels, stride_us, in_h_us, out_w_us, out_h_us, x_map, x_map_i32, y_dst, uv_dst,
                );
            }
            return;
        }
    }
    convert_scaled_8bit_scalar::<R, G, B>(
        pixels, stride_us, in_h_us, out_w_us, out_h_us, x_map, y_dst, uv_dst,
    );
}

#[allow(clippy::too_many_arguments)]
fn convert_scaled_8bit_scalar<const R: usize, const G: usize, const B: usize>(
    pixels: &[u8],
    stride_us: usize,
    in_h_us: usize,
    out_w_us: usize,
    out_h_us: usize,
    x_map: &[usize],
    y_dst: &mut [u8],
    uv_dst: &mut [u8],
) {
    for dy in (0..out_h_us).step_by(2) {
        let sy0 = (dy * in_h_us) / out_h_us;
        let sy1 = ((dy + 1).min(out_h_us - 1) * in_h_us) / out_h_us;
        let row0 = &pixels[sy0 * stride_us..];
        let row1 = &pixels[sy1 * stride_us..];
        let (y_out0, y_out1) = y_dst[dy * out_w_us..(dy + 2) * out_w_us].split_at_mut(out_w_us);
        let uv_out = &mut uv_dst[(dy / 2) * out_w_us..(dy / 2 + 1) * out_w_us];

        let (x_chunks, _) = x_map.as_chunks::<2>();
        let (y0_chunks, _) = y_out0.as_chunks_mut::<2>();
        let (y1_chunks, _) = y_out1.as_chunks_mut::<2>();
        let (uv_chunks, _) = uv_out.as_chunks_mut::<2>();

        for (((&[o0, o1], y0), y1), uv) in
            x_chunks.iter().zip(y0_chunks).zip(y1_chunks).zip(uv_chunks)
        {
            let p00 = &row0[o0..o0 + 4];
            let p01 = &row0[o1..o1 + 4];
            let p10 = &row1[o0..o0 + 4];
            let p11 = &row1[o1..o1 + 4];

            let (r00, g00, b00) = (i32::from(p00[R]), i32::from(p00[G]), i32::from(p00[B]));
            let (r01, g01, b01) = (i32::from(p01[R]), i32::from(p01[G]), i32::from(p01[B]));
            let (r10, g10, b10) = (i32::from(p10[R]), i32::from(p10[G]), i32::from(p10[B]));
            let (r11, g11, b11) = (i32::from(p11[R]), i32::from(p11[G]), i32::from(p11[B]));

            y0[0] = rgb_to_y(r00, g00, b00);
            y0[1] = rgb_to_y(r01, g01, b01);
            y1[0] = rgb_to_y(r10, g10, b10);
            y1[1] = rgb_to_y(r11, g11, b11);

            let r = (r00 + r01 + r10 + r11 + 2) >> 2;
            let g = (g00 + g01 + g10 + g11 + 2) >> 2;
            let b = (b00 + b01 + b10 + b11 + 2) >> 2;
            uv[0] = (((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128).clamp(16, 240) as u8;
            uv[1] = (((112 * r - 94 * g - 18 * b + 128) >> 8) + 128).clamp(16, 240) as u8;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn convert_unscaled_generic(
    pixels: &[u8],
    stride_us: usize,
    in_h_us: usize,
    out_w_us: usize,
    out_h_us: usize,
    format: PixelFormat,
    y_dst: &mut [u8],
    uv_dst: &mut [u8],
) {
    for dy in (0..out_h_us).step_by(2) {
        let row0 = &pixels[dy * stride_us..];
        let row1 = &pixels[(dy + 1).min(in_h_us - 1) * stride_us..];
        let (y_out0, y_out1) = y_dst[dy * out_w_us..(dy + 2) * out_w_us].split_at_mut(out_w_us);
        let uv_out = &mut uv_dst[(dy / 2) * out_w_us..(dy / 2 + 1) * out_w_us];

        for dx in (0..out_w_us).step_by(2) {
            write_2x2(
                y_out0,
                y_out1,
                uv_out,
                dx,
                format.sample(row0, dx),
                format.sample(row0, dx + 1),
                format.sample(row1, dx),
                format.sample(row1, dx + 1),
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn convert_scaled_generic(
    pixels: &[u8],
    stride_us: usize,
    in_h_us: usize,
    out_w_us: usize,
    out_h_us: usize,
    format: PixelFormat,
    x_map: &[usize],
    y_dst: &mut [u8],
    uv_dst: &mut [u8],
) {
    for dy in (0..out_h_us).step_by(2) {
        let sy0 = (dy * in_h_us) / out_h_us;
        let sy1 = ((dy + 1).min(out_h_us - 1) * in_h_us) / out_h_us;
        let row0 = &pixels[sy0 * stride_us..];
        let row1 = &pixels[sy1 * stride_us..];
        let (y_out0, y_out1) = y_dst[dy * out_w_us..(dy + 2) * out_w_us].split_at_mut(out_w_us);
        let uv_out = &mut uv_dst[(dy / 2) * out_w_us..(dy / 2 + 1) * out_w_us];

        for dx in (0..out_w_us).step_by(2) {
            let sx0 = x_map[dx] / 4;
            let sx1 = x_map[dx + 1] / 4;
            write_2x2(
                y_out0,
                y_out1,
                uv_out,
                dx,
                format.sample(row0, sx0),
                format.sample(row0, sx1),
                format.sample(row1, sx0),
                format.sample(row1, sx1),
            );
        }
    }
}

#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn write_2x2(
    y_out0: &mut [u8],
    y_out1: &mut [u8],
    uv_out: &mut [u8],
    dx: usize,
    (r00, g00, b00): (i32, i32, i32),
    (r01, g01, b01): (i32, i32, i32),
    (r10, g10, b10): (i32, i32, i32),
    (r11, g11, b11): (i32, i32, i32),
) {
    y_out0[dx] = rgb_to_y(r00, g00, b00);
    y_out0[dx + 1] = rgb_to_y(r01, g01, b01);
    y_out1[dx] = rgb_to_y(r10, g10, b10);
    y_out1[dx + 1] = rgb_to_y(r11, g11, b11);

    let r = (r00 + r01 + r10 + r11 + 2) >> 2;
    let g = (g00 + g01 + g10 + g11 + 2) >> 2;
    let b = (b00 + b01 + b10 + b11 + 2) >> 2;
    uv_out[dx] = (((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128).clamp(16, 240) as u8;
    uv_out[dx + 1] = (((112 * r - 94 * g - 18 * b + 128) >> 8) + 128).clamp(16, 240) as u8;
}

#[inline(always)]
fn rgb_to_y(r: i32, g: i32, b: i32) -> u8 {
    (((66 * r + 129 * g + 25 * b + 128) >> 8) + 16).clamp(16, 235) as u8
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f")]
#[inline]
unsafe fn avx512_pair_to_nv12<const R: usize, const G: usize, const B: usize>(
    p0: std::arch::x86_64::__m512i,
    p1: std::arch::x86_64::__m512i,
    y_out0: *mut u8,
    y_out1: *mut u8,
    uv_out: *mut u8,
) {
    use std::arch::x86_64::*;

    let mask_ff = _mm512_set1_epi32(0xFF);
    let c66 = _mm512_set1_epi32(66);
    let c129 = _mm512_set1_epi32(129);
    let c25 = _mm512_set1_epi32(25);
    let c128 = _mm512_set1_epi32(128);
    let c16 = _mm512_set1_epi32(16);
    let c235 = _mm512_set1_epi32(235);
    let c240 = _mm512_set1_epi32(240);
    let c2 = _mm512_set1_epi32(2);
    let cm38 = _mm512_set1_epi32(-38);
    let cm74 = _mm512_set1_epi32(-74);
    let c112 = _mm512_set1_epi32(112);
    let cm94 = _mm512_set1_epi32(-94);
    let cm18 = _mm512_set1_epi32(-18);

    let extract = |v: __m512i, lane: usize| -> __m512i {
        match lane {
            0 => _mm512_and_si512(v, mask_ff),
            1 => _mm512_and_si512(_mm512_srli_epi32(v, 8), mask_ff),
            2 => _mm512_and_si512(_mm512_srli_epi32(v, 16), mask_ff),
            _ => _mm512_srli_epi32(v, 24),
        }
    };

    let (r0, g0, b0) = (extract(p0, R), extract(p0, G), extract(p0, B));
    let (r1, g1, b1) = (extract(p1, R), extract(p1, G), extract(p1, B));

    let y0 = _mm512_min_epi32(
        _mm512_max_epi32(
            _mm512_add_epi32(
                _mm512_srai_epi32(
                    _mm512_add_epi32(
                        _mm512_add_epi32(_mm512_mullo_epi32(c66, r0), _mm512_mullo_epi32(c129, g0)),
                        _mm512_add_epi32(_mm512_mullo_epi32(c25, b0), c128),
                    ),
                    8,
                ),
                c16,
            ),
            c16,
        ),
        c235,
    );
    let y1 = _mm512_min_epi32(
        _mm512_max_epi32(
            _mm512_add_epi32(
                _mm512_srai_epi32(
                    _mm512_add_epi32(
                        _mm512_add_epi32(_mm512_mullo_epi32(c66, r1), _mm512_mullo_epi32(c129, g1)),
                        _mm512_add_epi32(_mm512_mullo_epi32(c25, b1), c128),
                    ),
                    8,
                ),
                c16,
            ),
            c16,
        ),
        c235,
    );

    // 2x2 chroma box average in every even 32-bit lane (0, 2, 4, ..., 14).
    let r_v = _mm512_add_epi32(r0, r1);
    let g_v = _mm512_add_epi32(g0, g1);
    let b_v = _mm512_add_epi32(b0, b1);
    let r_avg = _mm512_srai_epi32(
        _mm512_add_epi32(_mm512_add_epi32(r_v, _mm512_srli_epi64(r_v, 32)), c2),
        2,
    );
    let g_avg = _mm512_srai_epi32(
        _mm512_add_epi32(_mm512_add_epi32(g_v, _mm512_srli_epi64(g_v, 32)), c2),
        2,
    );
    let b_avg = _mm512_srai_epi32(
        _mm512_add_epi32(_mm512_add_epi32(b_v, _mm512_srli_epi64(b_v, 32)), c2),
        2,
    );

    let u = _mm512_min_epi32(
        _mm512_max_epi32(
            _mm512_add_epi32(
                _mm512_srai_epi32(
                    _mm512_add_epi32(
                        _mm512_add_epi32(
                            _mm512_mullo_epi32(cm38, r_avg),
                            _mm512_mullo_epi32(cm74, g_avg),
                        ),
                        _mm512_add_epi32(_mm512_mullo_epi32(c112, b_avg), c128),
                    ),
                    8,
                ),
                c128,
            ),
            c16,
        ),
        c240,
    );
    let v = _mm512_min_epi32(
        _mm512_max_epi32(
            _mm512_add_epi32(
                _mm512_srai_epi32(
                    _mm512_add_epi32(
                        _mm512_add_epi32(
                            _mm512_mullo_epi32(c112, r_avg),
                            _mm512_mullo_epi32(cm94, g_avg),
                        ),
                        _mm512_add_epi32(_mm512_mullo_epi32(cm18, b_avg), c128),
                    ),
                    8,
                ),
                c128,
            ),
            c16,
        ),
        c240,
    );
    // Interleave [u0, v0, u1, v1, ..., u7, v7] in 16 i32 lanes and pack to 16 u8s.
    let uv = _mm512_mask_blend_epi32(0xAAAA, u, _mm512_slli_epi64(v, 32));

    unsafe {
        _mm_storeu_si128(y_out0 as *mut __m128i, _mm512_cvtepi32_epi8(y0));
        _mm_storeu_si128(y_out1 as *mut __m128i, _mm512_cvtepi32_epi8(y1));
        _mm_storeu_si128(uv_out as *mut __m128i, _mm512_cvtepi32_epi8(uv));
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f")]
#[allow(clippy::too_many_arguments)]
unsafe fn convert_unscaled_8bit_avx512<const R: usize, const G: usize, const B: usize>(
    pixels: &[u8],
    stride_us: usize,
    in_h_us: usize,
    out_w_us: usize,
    out_h_us: usize,
    y_dst: &mut [u8],
    uv_dst: &mut [u8],
) {
    use std::arch::x86_64::*;

    let row_bytes = out_w_us * 4;
    let simd_w = out_w_us & !15;
    for dy in (0..out_h_us).step_by(2) {
        let row0 = &pixels[dy * stride_us..dy * stride_us + row_bytes];
        let row1_y = (dy + 1).min(in_h_us - 1);
        let row1 = &pixels[row1_y * stride_us..row1_y * stride_us + row_bytes];
        let (y_out0, y_out1) = y_dst[dy * out_w_us..(dy + 2) * out_w_us].split_at_mut(out_w_us);
        let uv_out = &mut uv_dst[(dy / 2) * out_w_us..(dy / 2 + 1) * out_w_us];

        let mut dx = 0;
        while dx < simd_w {
            unsafe {
                let p0 = _mm512_loadu_si512(row0.as_ptr().add(dx * 4) as *const _);
                let p1 = _mm512_loadu_si512(row1.as_ptr().add(dx * 4) as *const _);
                avx512_pair_to_nv12::<R, G, B>(
                    p0,
                    p1,
                    y_out0.as_mut_ptr().add(dx),
                    y_out1.as_mut_ptr().add(dx),
                    uv_out.as_mut_ptr().add(dx),
                );
            }
            dx += 16;
        }
        while dx < out_w_us {
            let p0 = &row0[dx * 4..dx * 4 + 8];
            let p1 = &row1[dx * 4..dx * 4 + 8];
            write_2x2(
                y_out0,
                y_out1,
                uv_out,
                dx,
                (i32::from(p0[R]), i32::from(p0[G]), i32::from(p0[B])),
                (
                    i32::from(p0[4 + R]),
                    i32::from(p0[4 + G]),
                    i32::from(p0[4 + B]),
                ),
                (i32::from(p1[R]), i32::from(p1[G]), i32::from(p1[B])),
                (
                    i32::from(p1[4 + R]),
                    i32::from(p1[4 + G]),
                    i32::from(p1[4 + B]),
                ),
            );
            dx += 2;
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f")]
#[allow(clippy::too_many_arguments)]
unsafe fn convert_scaled_8bit_avx512<const R: usize, const G: usize, const B: usize>(
    pixels: &[u8],
    stride_us: usize,
    in_h_us: usize,
    out_w_us: usize,
    out_h_us: usize,
    x_map: &[usize],
    x_map_i32: &[i32],
    y_dst: &mut [u8],
    uv_dst: &mut [u8],
) {
    use std::arch::x86_64::*;

    let simd_w = out_w_us & !15;
    for dy in (0..out_h_us).step_by(2) {
        let sy0 = (dy * in_h_us) / out_h_us;
        let sy1 = ((dy + 1).min(out_h_us - 1) * in_h_us) / out_h_us;
        let row0 = &pixels[sy0 * stride_us..];
        let row1 = &pixels[sy1 * stride_us..];
        let (y_out0, y_out1) = y_dst[dy * out_w_us..(dy + 2) * out_w_us].split_at_mut(out_w_us);
        let uv_out = &mut uv_dst[(dy / 2) * out_w_us..(dy / 2 + 1) * out_w_us];

        let mut dx = 0;
        while dx < simd_w {
            unsafe {
                let idx = _mm512_loadu_si512(x_map_i32.as_ptr().add(dx) as *const _);
                let p0 = _mm512_i32gather_epi32::<1>(idx, row0.as_ptr() as *const _);
                let p1 = _mm512_i32gather_epi32::<1>(idx, row1.as_ptr() as *const _);
                avx512_pair_to_nv12::<R, G, B>(
                    p0,
                    p1,
                    y_out0.as_mut_ptr().add(dx),
                    y_out1.as_mut_ptr().add(dx),
                    uv_out.as_mut_ptr().add(dx),
                );
            }
            dx += 16;
        }
        while dx < out_w_us {
            let o0 = x_map[dx];
            let o1 = x_map[dx + 1];
            let p00 = &row0[o0..o0 + 4];
            let p01 = &row0[o1..o1 + 4];
            let p10 = &row1[o0..o0 + 4];
            let p11 = &row1[o1..o1 + 4];
            write_2x2(
                y_out0,
                y_out1,
                uv_out,
                dx,
                (i32::from(p00[R]), i32::from(p00[G]), i32::from(p00[B])),
                (i32::from(p01[R]), i32::from(p01[G]), i32::from(p01[B])),
                (i32::from(p10[R]), i32::from(p10[G]), i32::from(p10[B])),
                (i32::from(p11[R]), i32::from(p11[G]), i32::from(p11[B])),
            );
            dx += 2;
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[inline]
unsafe fn avx2_pair_to_nv12<const R: usize, const G: usize, const B: usize>(
    p0: std::arch::x86_64::__m256i,
    p1: std::arch::x86_64::__m256i,
    y_out0: *mut u8,
    y_out1: *mut u8,
    uv_out: *mut u8,
) {
    use std::arch::x86_64::*;

    let mask_ff = _mm256_set1_epi32(0xFF);
    let c66 = _mm256_set1_epi32(66);
    let c129 = _mm256_set1_epi32(129);
    let c25 = _mm256_set1_epi32(25);
    let c128 = _mm256_set1_epi32(128);
    let c16 = _mm256_set1_epi32(16);
    let c235 = _mm256_set1_epi32(235);
    let c240 = _mm256_set1_epi32(240);
    let c2 = _mm256_set1_epi32(2);
    let cm38 = _mm256_set1_epi32(-38);
    let cm74 = _mm256_set1_epi32(-74);
    let c112 = _mm256_set1_epi32(112);
    let cm94 = _mm256_set1_epi32(-94);
    let cm18 = _mm256_set1_epi32(-18);

    let r_shift = (R * 8) as i32;
    let g_shift = (G * 8) as i32;
    let b_shift = (B * 8) as i32;

    let shift = |v: __m256i, s: i32| -> __m256i {
        match s {
            0 => _mm256_and_si256(v, mask_ff),
            8 => _mm256_and_si256(_mm256_srli_epi32::<8>(v), mask_ff),
            16 => _mm256_and_si256(_mm256_srli_epi32::<16>(v), mask_ff),
            _ => _mm256_srli_epi32::<24>(v),
        }
    };
    let pack8 = |v: __m256i| -> u64 {
        let p16 = _mm256_packus_epi32(v, v);
        let p8 = _mm256_packus_epi16(p16, p16);
        let lo = _mm256_castsi256_si128(p8);
        let hi = _mm256_extracti128_si256::<1>(p8);
        let combined = _mm_unpacklo_epi32(lo, hi);
        _mm_cvtsi128_si64(combined) as u64
    };

    let (r0, g0, b0) = (shift(p0, r_shift), shift(p0, g_shift), shift(p0, b_shift));
    let (r1, g1, b1) = (shift(p1, r_shift), shift(p1, g_shift), shift(p1, b_shift));

    let y0 = _mm256_min_epi32(
        _mm256_max_epi32(
            _mm256_add_epi32(
                _mm256_srai_epi32::<8>(_mm256_add_epi32(
                    _mm256_add_epi32(_mm256_mullo_epi32(c66, r0), _mm256_mullo_epi32(c129, g0)),
                    _mm256_add_epi32(_mm256_mullo_epi32(c25, b0), c128),
                )),
                c16,
            ),
            c16,
        ),
        c235,
    );
    let y1 = _mm256_min_epi32(
        _mm256_max_epi32(
            _mm256_add_epi32(
                _mm256_srai_epi32::<8>(_mm256_add_epi32(
                    _mm256_add_epi32(_mm256_mullo_epi32(c66, r1), _mm256_mullo_epi32(c129, g1)),
                    _mm256_add_epi32(_mm256_mullo_epi32(c25, b1), c128),
                )),
                c16,
            ),
            c16,
        ),
        c235,
    );

    let r_v = _mm256_add_epi32(r0, r1);
    let g_v = _mm256_add_epi32(g0, g1);
    let b_v = _mm256_add_epi32(b0, b1);
    let r_avg = _mm256_srai_epi32::<2>(_mm256_add_epi32(
        _mm256_add_epi32(r_v, _mm256_srli_epi64::<32>(r_v)),
        c2,
    ));
    let g_avg = _mm256_srai_epi32::<2>(_mm256_add_epi32(
        _mm256_add_epi32(g_v, _mm256_srli_epi64::<32>(g_v)),
        c2,
    ));
    let b_avg = _mm256_srai_epi32::<2>(_mm256_add_epi32(
        _mm256_add_epi32(b_v, _mm256_srli_epi64::<32>(b_v)),
        c2,
    ));

    let u = _mm256_min_epi32(
        _mm256_max_epi32(
            _mm256_add_epi32(
                _mm256_srai_epi32::<8>(_mm256_add_epi32(
                    _mm256_add_epi32(
                        _mm256_mullo_epi32(cm38, r_avg),
                        _mm256_mullo_epi32(cm74, g_avg),
                    ),
                    _mm256_add_epi32(_mm256_mullo_epi32(c112, b_avg), c128),
                )),
                c128,
            ),
            c16,
        ),
        c240,
    );
    let v = _mm256_min_epi32(
        _mm256_max_epi32(
            _mm256_add_epi32(
                _mm256_srai_epi32::<8>(_mm256_add_epi32(
                    _mm256_add_epi32(
                        _mm256_mullo_epi32(c112, r_avg),
                        _mm256_mullo_epi32(cm94, g_avg),
                    ),
                    _mm256_add_epi32(_mm256_mullo_epi32(cm18, b_avg), c128),
                )),
                c128,
            ),
            c16,
        ),
        c240,
    );
    let uv = _mm256_blend_epi32::<0xAA>(u, _mm256_slli_epi64::<32>(v));

    unsafe {
        (y_out0 as *mut u64).write_unaligned(pack8(y0));
        (y_out1 as *mut u64).write_unaligned(pack8(y1));
        (uv_out as *mut u64).write_unaligned(pack8(uv));
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[allow(clippy::too_many_arguments)]
unsafe fn convert_unscaled_8bit_avx2<const R: usize, const G: usize, const B: usize>(
    pixels: &[u8],
    stride_us: usize,
    in_h_us: usize,
    out_w_us: usize,
    out_h_us: usize,
    y_dst: &mut [u8],
    uv_dst: &mut [u8],
) {
    use std::arch::x86_64::*;

    let row_bytes = out_w_us * 4;
    let simd_w = out_w_us & !7;
    for dy in (0..out_h_us).step_by(2) {
        let row0 = &pixels[dy * stride_us..dy * stride_us + row_bytes];
        let row1_y = (dy + 1).min(in_h_us - 1);
        let row1 = &pixels[row1_y * stride_us..row1_y * stride_us + row_bytes];
        let (y_out0, y_out1) = y_dst[dy * out_w_us..(dy + 2) * out_w_us].split_at_mut(out_w_us);
        let uv_out = &mut uv_dst[(dy / 2) * out_w_us..(dy / 2 + 1) * out_w_us];

        let mut dx = 0;
        while dx < simd_w {
            unsafe {
                let p0 = _mm256_loadu_si256(row0.as_ptr().add(dx * 4) as *const __m256i);
                let p1 = _mm256_loadu_si256(row1.as_ptr().add(dx * 4) as *const __m256i);
                avx2_pair_to_nv12::<R, G, B>(
                    p0,
                    p1,
                    y_out0.as_mut_ptr().add(dx),
                    y_out1.as_mut_ptr().add(dx),
                    uv_out.as_mut_ptr().add(dx),
                );
            }
            dx += 8;
        }
        while dx < out_w_us {
            let p0 = &row0[dx * 4..dx * 4 + 8];
            let p1 = &row1[dx * 4..dx * 4 + 8];
            write_2x2(
                y_out0,
                y_out1,
                uv_out,
                dx,
                (i32::from(p0[R]), i32::from(p0[G]), i32::from(p0[B])),
                (
                    i32::from(p0[4 + R]),
                    i32::from(p0[4 + G]),
                    i32::from(p0[4 + B]),
                ),
                (i32::from(p1[R]), i32::from(p1[G]), i32::from(p1[B])),
                (
                    i32::from(p1[4 + R]),
                    i32::from(p1[4 + G]),
                    i32::from(p1[4 + B]),
                ),
            );
            dx += 2;
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[allow(clippy::too_many_arguments)]
unsafe fn convert_scaled_8bit_avx2<const R: usize, const G: usize, const B: usize>(
    pixels: &[u8],
    stride_us: usize,
    in_h_us: usize,
    out_w_us: usize,
    out_h_us: usize,
    x_map: &[usize],
    x_map_i32: &[i32],
    y_dst: &mut [u8],
    uv_dst: &mut [u8],
) {
    use std::arch::x86_64::*;

    let simd_w = out_w_us & !7;
    for dy in (0..out_h_us).step_by(2) {
        let sy0 = (dy * in_h_us) / out_h_us;
        let sy1 = ((dy + 1).min(out_h_us - 1) * in_h_us) / out_h_us;
        let row0 = &pixels[sy0 * stride_us..];
        let row1 = &pixels[sy1 * stride_us..];
        let (y_out0, y_out1) = y_dst[dy * out_w_us..(dy + 2) * out_w_us].split_at_mut(out_w_us);
        let uv_out = &mut uv_dst[(dy / 2) * out_w_us..(dy / 2 + 1) * out_w_us];

        let mut dx = 0;
        while dx < simd_w {
            unsafe {
                let idx = _mm256_loadu_si256(x_map_i32.as_ptr().add(dx) as *const __m256i);
                let p0 = _mm256_i32gather_epi32::<1>(row0.as_ptr() as *const i32, idx);
                let p1 = _mm256_i32gather_epi32::<1>(row1.as_ptr() as *const i32, idx);
                avx2_pair_to_nv12::<R, G, B>(
                    p0,
                    p1,
                    y_out0.as_mut_ptr().add(dx),
                    y_out1.as_mut_ptr().add(dx),
                    uv_out.as_mut_ptr().add(dx),
                );
            }
            dx += 8;
        }
        while dx < out_w_us {
            let o0 = x_map[dx];
            let o1 = x_map[dx + 1];
            let p00 = &row0[o0..o0 + 4];
            let p01 = &row0[o1..o1 + 4];
            let p10 = &row1[o0..o0 + 4];
            let p11 = &row1[o1..o1 + 4];
            write_2x2(
                y_out0,
                y_out1,
                uv_out,
                dx,
                (i32::from(p00[R]), i32::from(p00[G]), i32::from(p00[B])),
                (i32::from(p01[R]), i32::from(p01[G]), i32::from(p01[B])),
                (i32::from(p10[R]), i32::from(p10[G]), i32::from(p10[B])),
                (i32::from(p11[R]), i32::from(p11[G]), i32::from(p11[B])),
            );
            dx += 2;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crop_at_the_bottom_right_excludes_adjacent_pixels() {
        let row = [255, 0, 0, 255, 0, 0, 255, 255, 0, 0, 255, 255];
        let bytes = row.repeat(2);
        let mut cpu = CpuConverter::default();
        let image = RgbImage {
            pixels: &bytes[4..],
            stride: 12,
            width: 2,
            height: 2,
            format: PixelFormat::Bgra,
        };
        let result = cpu.convert(&image, Resolution::Source).unwrap();
        let red = [0, 0, 255, 255].repeat(4);
        let expected = cpu
            .convert(
                &RgbImage {
                    pixels: &red,
                    stride: 8,
                    ..image
                },
                Resolution::Source,
            )
            .unwrap();
        assert_eq!(result.cpu_nv12(), expected.cpu_nv12());
        assert!(
            cpu.convert(
                &RgbImage {
                    pixels: &bytes[4..23],
                    ..image
                },
                Resolution::Source
            )
            .is_none()
        );
    }

    #[test]
    fn converts_xrgb_and_10bit_formats_to_matching_nv12() {
        let mut cpu = CpuConverter::default();
        let bgra = [0, 0, 255, 255].repeat(4);
        let expected = cpu
            .convert(
                &RgbImage {
                    pixels: &bgra,
                    stride: 8,
                    width: 2,
                    height: 2,
                    format: PixelFormat::Bgra,
                },
                Resolution::Source,
            )
            .unwrap();

        // xRGB pure red: [X, R=255, G=0, B=0]
        let xrgb = [0, 255, 0, 0].repeat(4);
        // xRGB_210LE pure red: R=1023 at bits 20..30
        let xrgb10 = (0x3ffu32 << 20).to_le_bytes().repeat(4);
        // xBGR_210LE pure red: R=1023 at bits 0..10
        let xbgr10 = 0x3ffu32.to_le_bytes().repeat(4);

        for (format, pixels) in [
            (PixelFormat::Xrgb, xrgb),
            (PixelFormat::Xrgb210Le, xrgb10),
            (PixelFormat::Xbgr210Le, xbgr10),
        ] {
            let got = cpu
                .convert(
                    &RgbImage {
                        pixels: &pixels,
                        stride: 8,
                        width: 2,
                        height: 2,
                        format,
                    },
                    Resolution::Source,
                )
                .unwrap();
            assert_eq!(got.cpu_nv12(), expected.cpu_nv12(), "format {format:?}");
        }
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn simd_matches_scalar_bit_for_bit() {
        let (in_w, in_h) = (50usize, 6usize);
        let (out_w, out_h) = (38usize, 4usize);
        let pixels: Vec<u8> = (0..in_w * in_h * 4)
            .map(|i| ((i * 37 + 11) % 256) as u8)
            .collect();
        let x_map: Vec<usize> = (0..out_w).map(|x| ((x * in_w) / out_w) * 4).collect();
        let x_map_i32: Vec<i32> = x_map.iter().map(|&o| o as i32).collect();

        macro_rules! check_order {
            ($r:literal, $g:literal, $b:literal) => {
                let mut ref_y = vec![0u8; in_w * in_h];
                let mut ref_uv = vec![0u8; in_w * (in_h / 2)];
                convert_unscaled_8bit_scalar::<$r, $g, $b>(
                    &pixels,
                    in_w * 4,
                    in_h,
                    in_w,
                    in_h,
                    &mut ref_y,
                    &mut ref_uv,
                );
                let mut ref_sy = vec![0u8; out_w * out_h];
                let mut ref_suv = vec![0u8; out_w * (out_h / 2)];
                convert_scaled_8bit_scalar::<$r, $g, $b>(
                    &pixels,
                    in_w * 4,
                    in_h,
                    out_w,
                    out_h,
                    &x_map,
                    &mut ref_sy,
                    &mut ref_suv,
                );

                if std::arch::is_x86_feature_detected!("avx2") {
                    let mut y = vec![0u8; in_w * in_h];
                    let mut uv = vec![0u8; in_w * (in_h / 2)];
                    unsafe {
                        convert_unscaled_8bit_avx2::<$r, $g, $b>(
                            &pixels,
                            in_w * 4,
                            in_h,
                            in_w,
                            in_h,
                            &mut y,
                            &mut uv,
                        );
                    }
                    assert_eq!(y, ref_y, "avx2 unscaled Y mismatch");
                    assert_eq!(uv, ref_uv, "avx2 unscaled UV mismatch");

                    let mut sy = vec![0u8; out_w * out_h];
                    let mut suv = vec![0u8; out_w * (out_h / 2)];
                    unsafe {
                        convert_scaled_8bit_avx2::<$r, $g, $b>(
                            &pixels,
                            in_w * 4,
                            in_h,
                            out_w,
                            out_h,
                            &x_map,
                            &x_map_i32,
                            &mut sy,
                            &mut suv,
                        );
                    }
                    assert_eq!(sy, ref_sy, "avx2 scaled Y mismatch");
                    assert_eq!(suv, ref_suv, "avx2 scaled UV mismatch");
                }

                if std::arch::is_x86_feature_detected!("avx512f") {
                    let mut y = vec![0u8; in_w * in_h];
                    let mut uv = vec![0u8; in_w * (in_h / 2)];
                    unsafe {
                        convert_unscaled_8bit_avx512::<$r, $g, $b>(
                            &pixels,
                            in_w * 4,
                            in_h,
                            in_w,
                            in_h,
                            &mut y,
                            &mut uv,
                        );
                    }
                    assert_eq!(y, ref_y, "avx512 unscaled Y mismatch");
                    assert_eq!(uv, ref_uv, "avx512 unscaled UV mismatch");

                    let mut sy = vec![0u8; out_w * out_h];
                    let mut suv = vec![0u8; out_w * (out_h / 2)];
                    unsafe {
                        convert_scaled_8bit_avx512::<$r, $g, $b>(
                            &pixels,
                            in_w * 4,
                            in_h,
                            out_w,
                            out_h,
                            &x_map,
                            &x_map_i32,
                            &mut sy,
                            &mut suv,
                        );
                    }
                    assert_eq!(sy, ref_sy, "avx512 scaled Y mismatch");
                    assert_eq!(suv, ref_suv, "avx512 scaled UV mismatch");
                }
            };
        }

        check_order!(2, 1, 0);
        check_order!(0, 1, 2);
        check_order!(1, 2, 3);
    }
}
