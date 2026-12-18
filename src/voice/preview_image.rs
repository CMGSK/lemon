//! A still frame of our share, as the JPEG uploaded for its preview.

use image::codecs::jpeg::JpegEncoder;
use image::{ExtendedColorType, RgbImage};

use super::frame_pixels::PreviewConverter;
use super::screen_capture::PreviewFrame;

const MAX_BYTES: usize = 1_000_000;
const MAX_SIDE: u32 = 640;
const MIN_SIDE: u32 = 160;
const QUALITY: u8 = 70;
const MIN_QUALITY: u8 = 40;
const QUALITY_STEP: u8 = 15;
const SIDE_STEP: f64 = 0.8;
const ATTEMPTS: usize = 6;

/// `frame` as a JPEG of at most 1 MB with no side over 640 pixels, trading
/// quality before size. `None` when no attempt fits.
pub fn encode(frame: &PreviewFrame) -> Option<Vec<u8>> {
    encode_within(frame, MAX_BYTES)
}

fn encode_within(frame: &PreviewFrame, max_bytes: usize) -> Option<Vec<u8>> {
    let mut converter = PreviewConverter::default();
    let mut cached: Option<(u32, RgbImage)> = None;
    for (side, quality) in attempts() {
        let rgb = match &cached {
            Some((cached_side, rgb)) if *cached_side == side => rgb,
            _ => {
                let rgb = converter.rgb(frame, side)?;
                &cached.insert((side, rgb)).1
            }
        };
        if let Some(jpeg) = encode_rgb(rgb, quality)
            && jpeg.len() <= max_bytes
        {
            return Some(jpeg);
        }
    }
    None
}

/// The longest side and quality of each attempt.
fn attempts() -> impl Iterator<Item = (u32, u8)> {
    std::iter::successors(Some((MAX_SIDE, QUALITY)), |&(side, quality)| {
        Some(if quality >= MIN_QUALITY + QUALITY_STEP {
            (side, quality - QUALITY_STEP)
        } else {
            (((side as f64 * SIDE_STEP) as u32).max(MIN_SIDE), quality)
        })
    })
    .take(ATTEMPTS)
}

fn encode_rgb(rgb: &RgbImage, quality: u8) -> Option<Vec<u8>> {
    let (width, height) = rgb.dimensions();
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, quality)
        .encode(rgb, width, height, ExtendedColorType::Rgb8)
        .ok()?;
    Some(jpeg)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use image::GenericImageView as _;

    use super::*;
    use crate::voice::frame_pixels::tests::frame;
    use crate::voice::screen_capture::{CapturedFrame, FrameData};

    fn noise(width: u32, height: u32) -> PreviewFrame {
        let mut rng = fastrand::Rng::with_seed(7);
        let y_len = (width * height) as usize;
        let stride_uv = width.div_ceil(2) * 2;
        let uv_len = (stride_uv * height.div_ceil(2)) as usize;
        let mut nv12 = vec![0u8; y_len + uv_len];
        rng.fill(&mut nv12);
        PreviewFrame::from_captured(Arc::new(CapturedFrame {
            width,
            height,
            data: FrameData::Cpu(bytes::Bytes::from(nv12)),
        }))
    }

    #[test]
    fn encodes_a_jpeg_of_the_frame() {
        let jpeg = encode(&frame(320, 200, [220, 30, 30])).expect("jpeg");
        assert_eq!(&jpeg[..3], &[0xFF, 0xD8, 0xFF]);
        let image = image::load_from_memory(&jpeg).expect("decodes");
        assert_eq!(image.dimensions(), (320, 200));
        let [r, g, b, _] = image.get_pixel(160, 100).0;
        assert!(r > 180 && g < 70 && b < 70, "{r} {g} {b}");
    }

    #[test]
    fn lowers_quality_then_size_until_it_fits() {
        let frame = noise(1280, 720);
        let mut converter = PreviewConverter::default();
        let sizes: Vec<usize> = attempts()
            .map(|(side, quality)| {
                let rgb = converter.rgb(&frame, side).unwrap();
                encode_rgb(&rgb, quality).unwrap().len()
            })
            .collect();
        assert!(sizes.is_sorted_by(|a, b| a > b), "{sizes:?}");
        let jpeg = encode_within(&frame, sizes[4]).expect("fits");
        assert_eq!(jpeg.len(), sizes[4]);
        let image = image::load_from_memory(&jpeg).expect("decodes");
        assert_eq!(image.dimensions(), (409, 230));
        assert_eq!(encode_within(&frame, sizes[5] - 1), None);
    }
}
