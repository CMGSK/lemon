//! Captured RGB in system memory, converted to tightly-packed NV12 (and scaled
//! if needed).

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
    /// Tightly-packed NV12 (`width * height * 3 / 2` bytes) in system memory.
    Cpu(Vec<u8>),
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
        let mut nv12 = vec![0u8; y_len + uv_len];
        let (y_dst, uv_dst) = nv12.split_at_mut(y_len);

        let sample_rgb = |row_slice: &[u8], sx: usize| format.sample(row_slice, sx);

        if out_w_us == in_w_us && out_h_us == in_h_us {
            // Unscaled 1:1 fast path: skip X/Y index table lookups.
            for dy in (0..out_h_us).step_by(2) {
                let row0 = &pixels[dy * stride_us..];
                let row1 = &pixels[(dy + 1).min(in_h_us - 1) * stride_us..];
                let (y_out0, y_out1) =
                    y_dst[dy * out_w_us..(dy + 2) * out_w_us].split_at_mut(out_w_us);
                let uv_out = &mut uv_dst[(dy / 2) * out_w_us..(dy / 2 + 1) * out_w_us];

                for dx in (0..out_w_us).step_by(2) {
                    let (r00, g00, b00) = sample_rgb(row0, dx);
                    let (r01, g01, b01) = sample_rgb(row0, dx + 1);
                    let (r10, g10, b10) = sample_rgb(row1, dx);
                    let (r11, g11, b11) = sample_rgb(row1, dx + 1);
                    write_2x2(
                        y_out0,
                        y_out1,
                        uv_out,
                        dx,
                        (r00, g00, b00),
                        (r01, g01, b01),
                        (r10, g10, b10),
                        (r11, g11, b11),
                    );
                }
            }
        } else {
            if self.x_map_dims != (in_w_us, out_w_us) {
                self.x_map.clear();
                self.x_map
                    .extend((0..out_w_us).map(|x| (x * in_w_us) / out_w_us));
                self.x_map_dims = (in_w_us, out_w_us);
            }
            let x_map = &self.x_map;

            // BT.601 limited-range RGB -> NV12 (2x2 chroma subsampling).
            for dy in (0..out_h_us).step_by(2) {
                let sy0 = (dy * in_h_us) / out_h_us;
                let sy1 = ((dy + 1).min(out_h_us - 1) * in_h_us) / out_h_us;
                let row0 = &pixels[sy0 * stride_us..];
                let row1 = &pixels[sy1 * stride_us..];
                let (y_out0, y_out1) =
                    y_dst[dy * out_w_us..(dy + 2) * out_w_us].split_at_mut(out_w_us);
                let uv_out = &mut uv_dst[(dy / 2) * out_w_us..(dy / 2 + 1) * out_w_us];

                for dx in (0..out_w_us).step_by(2) {
                    let sx0 = x_map[dx];
                    let sx1 = x_map[dx + 1];

                    let (r00, g00, b00) = sample_rgb(row0, sx0);
                    let (r01, g01, b01) = sample_rgb(row0, sx1);
                    let (r10, g10, b10) = sample_rgb(row1, sx0);
                    let (r11, g11, b11) = sample_rgb(row1, sx1);
                    write_2x2(
                        y_out0,
                        y_out1,
                        uv_out,
                        dx,
                        (r00, g00, b00),
                        (r01, g01, b01),
                        (r10, g10, b10),
                        (r11, g11, b11),
                    );
                }
            }
        }

        Some(CapturedFrame {
            width: out_w,
            height: out_h,
            data: FrameData::Cpu(nv12),
        })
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
}
