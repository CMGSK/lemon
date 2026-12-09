//! The `image` crate decode that `play` used before it composited BGRA
//! itself. Tests and the benchmark hold the new decoders to its pixels.
use std::io::Cursor;

use anyhow::Result;
use image::codecs::{gif::GifDecoder, webp::WebPDecoder};
use image::{AnimationDecoder, Frame, ImageDecoder, ImageFormat, Rgba};

pub fn frames(bytes: &[u8], format: ImageFormat) -> Result<image::Frames<'_>> {
    let source = Cursor::new(bytes);
    match format {
        ImageFormat::Gif => {
            let mut decoder = GifDecoder::new(source)?;
            decoder.set_limits(image::Limits::default())?;
            Ok(decoder.into_frames())
        }
        ImageFormat::WebP => {
            let mut decoder = WebPDecoder::new(source)?;
            if decoder.has_animation() {
                decoder.set_background_color(Rgba([0; 4]))?;
                return Ok(decoder.into_frames());
            }
            still(bytes)
        }
        _ => still(bytes),
    }
}

fn still(bytes: &[u8]) -> Result<image::Frames<'static>> {
    let pixels = image::load_from_memory(bytes)?.into_rgba8();
    Ok(image::Frames::new(Box::new(std::iter::once(Ok(
        Frame::new(pixels),
    )))))
}

pub fn bgra(mut frame: Frame) -> Frame {
    for pixel in frame.buffer_mut().as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    frame
}
