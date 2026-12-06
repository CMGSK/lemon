//! Captured RGB in system memory, converted to I420 on the CPU.

use livekit::webrtc::native::yuv_helper;
use livekit::webrtc::prelude::{I420Buffer, VideoBuffer as _};

use crate::voice::share_settings::Resolution;

/// 32-bit RGB, named by its bytes in memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PixelFormat {
    Bgrx,
    Bgra,
    Rgbx,
    Rgba,
}

impl PixelFormat {
    /// Blue in the first byte, which libyuv calls ARGB.
    fn blue_first(self) -> bool {
        matches!(self, Self::Bgrx | Self::Bgra)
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

/// Keeps the full-size I420 frame between frames that are scaled.
#[derive(Default)]
pub struct CpuConverter {
    scale_input: Option<I420Buffer>,
    packed: Vec<u8>,
}

impl CpuConverter {
    /// `image` as I420, scaled to fit `resolution`. `None` for an empty or
    /// truncated image.
    pub fn convert(&mut self, image: &RgbImage, resolution: Resolution) -> Option<I420Buffer> {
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
        // A crop ending on the last row can omit its trailing padding.
        // libyuv's Rust binding requires stride * height accessible bytes.
        let (pixels, stride) = if pixels.len() >= rows {
            (pixels, stride)
        } else {
            let needed = rows - (stride - row_bytes) as usize;
            let source = pixels.get(..needed)?;
            self.packed.clear();
            for row in source.chunks(stride as usize) {
                self.packed.extend_from_slice(&row[..row_bytes as usize]);
            }
            (self.packed.as_slice(), row_bytes)
        };
        let output_size = resolution.fit(width, height);
        if self
            .scale_input
            .as_ref()
            .is_some_and(|input| (input.width(), input.height()) != (width, height))
        {
            self.scale_input = None;
        }
        let buffer = self
            .scale_input
            .get_or_insert_with(|| I420Buffer::new(width, height));
        let (stride_y, stride_u, stride_v) = buffer.strides();
        let (y, u, v) = buffer.data_mut();
        let to_i420 = if format.blue_first() {
            yuv_helper::argb_to_i420
        } else {
            yuv_helper::abgr_to_i420
        };
        to_i420(
            pixels,
            stride,
            y,
            stride_y,
            u,
            stride_u,
            v,
            stride_v,
            width as i32,
            height as i32,
        );
        let (fit_width, fit_height) = output_size;
        if output_size == (width, height) {
            self.scale_input.take()
        } else {
            Some(buffer.scale(fit_width as i32, fit_height as i32))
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
        assert_eq!(result.data(), expected.data());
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
}
