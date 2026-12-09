//! A still frame of our share, as the JPEG uploaded for its preview.

use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, ExtendedColorType};
use livekit::webrtc::prelude::I420Buffer;

use super::frame_pixels;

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
pub fn encode(frame: &mut I420Buffer) -> Option<Vec<u8>> {
    encode_within(frame, MAX_BYTES)
}

fn encode_within(frame: &mut I420Buffer, max_bytes: usize) -> Option<Vec<u8>> {
    attempts()
        .filter_map(|(side, quality)| jpeg(frame, side, quality))
        .find(|jpeg| jpeg.len() <= max_bytes)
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

fn jpeg(frame: &mut I420Buffer, max_side: u32, quality: u8) -> Option<Vec<u8>> {
    let rgb = DynamicImage::from(frame_pixels::rgba(frame, max_side)).into_rgb8();
    let (width, height) = rgb.dimensions();
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, quality)
        .encode(&rgb, width, height, ExtendedColorType::Rgb8)
        .ok()?;
    Some(jpeg)
}

#[cfg(test)]
mod tests {
    use image::GenericImageView as _;

    use super::*;
    use crate::voice::frame_pixels::tests::frame;

    fn noise(width: u32, height: u32) -> I420Buffer {
        let mut frame = I420Buffer::new(width, height);
        let mut rng = fastrand::Rng::with_seed(7);
        let (y, u, v) = frame.data_mut();
        for plane in [y, u, v] {
            rng.fill(plane);
        }
        frame
    }

    #[test]
    fn encodes_a_jpeg_of_the_frame() {
        let jpeg = encode(&mut frame(320, 200, [220, 30, 30])).expect("jpeg");
        assert_eq!(&jpeg[..3], &[0xFF, 0xD8, 0xFF]);
        let image = image::load_from_memory(&jpeg).expect("decodes");
        assert_eq!(image.dimensions(), (320, 200));
        let [r, g, b, _] = image.get_pixel(160, 100).0;
        assert!(r > 180 && g < 70 && b < 70, "{r} {g} {b}");
    }

    #[test]
    fn shrinks_the_longest_side_to_640_keeping_the_aspect_ratio() {
        let image = image::load_from_memory(&encode(&mut frame(1920, 1080, [0; 3])).unwrap())
            .expect("decodes");
        assert_eq!(image.dimensions(), (640, 360));
        let image = image::load_from_memory(&encode(&mut frame(1000, 2000, [0; 3])).unwrap())
            .expect("decodes");
        assert_eq!(image.dimensions(), (320, 640));
    }

    #[test]
    fn lowers_quality_then_size_until_it_fits() {
        let mut frame = noise(1280, 720);
        let sizes: Vec<usize> = attempts()
            .map(|(side, quality)| jpeg(&mut frame, side, quality).unwrap().len())
            .collect();
        assert!(sizes.is_sorted_by(|a, b| a > b), "{sizes:?}");
        let jpeg = encode_within(&mut frame, sizes[4]).expect("fits");
        assert_eq!(jpeg.len(), sizes[4]);
        let image = image::load_from_memory(&jpeg).expect("decodes");
        assert_eq!(image.dimensions(), (409, 230));
        assert_eq!(encode_within(&mut frame, sizes[5] - 1), None);
    }

    #[test]
    fn tries_six_steps_down_to_quality_40_then_smaller() {
        assert_eq!(
            attempts().collect::<Vec<_>>(),
            [
                (640, 70),
                (640, 55),
                (640, 40),
                (512, 40),
                (409, 40),
                (327, 40)
            ]
        );
    }
}
