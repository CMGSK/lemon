//! A frame of our share as pixels, shrunk to a size we can afford.

use image::RgbaImage;
use livekit::webrtc::native::yuv_helper;
use livekit::webrtc::prelude::{I420Buffer, VideoBuffer as _};

/// R, G, B, A in memory, as image encoders take it.
pub fn rgba(frame: &mut I420Buffer, max_side: u32) -> RgbaImage {
    convert(frame, max_side, yuv_helper::i420_to_abgr)
}

/// B, G, R, A in memory, as GPUI draws it.
pub fn bgra(frame: &mut I420Buffer, max_side: u32) -> RgbaImage {
    convert(frame, max_side, yuv_helper::i420_to_argb)
}

/// libyuv names its layouts by the bytes of a little-endian word, the reverse
/// of their order in memory.
type Converter = fn(&[u8], u32, &[u8], u32, &[u8], u32, &mut [u8], u32, i32, i32);

fn convert(frame: &mut I420Buffer, max_side: u32, convert: Converter) -> RgbaImage {
    let (width, height) = fit(frame.width(), frame.height(), max_side);
    let scaled = frame.scale(width as i32, height as i32);
    let (stride_y, stride_u, stride_v) = scaled.strides();
    let (y, u, v) = scaled.data();
    let mut pixels = RgbaImage::new(width, height);
    convert(
        y,
        stride_y,
        u,
        stride_u,
        v,
        stride_v,
        &mut pixels,
        width * 4,
        width as i32,
        height as i32,
    );
    pixels
}

/// `width` x `height` shrunk to have no side over `max_side`, keeping its
/// aspect ratio. Never enlarged.
fn fit(width: u32, height: u32, max_side: u32) -> (u32, u32) {
    let longest = width.max(height);
    if longest <= max_side {
        return (width, height);
    }
    let shrink = |side: u32| ((side as u64 * max_side as u64 / longest as u64) as u32).max(1);
    (shrink(width), shrink(height))
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// A frame of one color.
    pub(in crate::voice) fn frame(width: u32, height: u32, rgb: [u8; 3]) -> I420Buffer {
        let pixels: Vec<u8> = (0..width * height)
            .flat_map(|_| [rgb[0], rgb[1], rgb[2], 255])
            .collect();
        let mut frame = I420Buffer::new(width, height);
        let (stride_y, stride_u, stride_v) = frame.strides();
        let (y, u, v) = frame.data_mut();
        yuv_helper::abgr_to_i420(
            &pixels,
            width * 4,
            y,
            stride_y,
            u,
            stride_u,
            v,
            stride_v,
            width as i32,
            height as i32,
        );
        frame
    }

    fn is_red([r, g, b]: [u8; 3]) -> bool {
        r > 180 && g < 70 && b < 70
    }

    #[test]
    fn shrinks_the_longest_side_keeping_the_aspect_ratio() {
        let red = [220, 30, 30];
        assert_eq!(
            rgba(&mut frame(1920, 1080, red), 960).dimensions(),
            (960, 540)
        );
        assert_eq!(
            rgba(&mut frame(1000, 2000, red), 640).dimensions(),
            (320, 640)
        );
        assert_eq!(
            rgba(&mut frame(320, 200, red), 640).dimensions(),
            (320, 200)
        );
    }

    #[test]
    fn lays_the_colors_out_in_either_order() {
        let mut red = frame(64, 36, [220, 30, 30]);
        let [r, g, b, _] = rgba(&mut red, 64).get_pixel(32, 18).0;
        assert!(is_red([r, g, b]), "{r} {g} {b}");
        let [b, g, r, _] = bgra(&mut red, 64).get_pixel(32, 18).0;
        assert!(is_red([r, g, b]), "{r} {g} {b}");
    }
}
