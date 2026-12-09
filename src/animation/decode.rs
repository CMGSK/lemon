use std::io::Cursor;
use std::sync::Arc;

use anyhow::{Result, ensure};
use gpui_kit::RenderImage;
use image::codecs::{gif::GifDecoder, webp::WebPDecoder};
use image::{AnimationDecoder, Frame, ImageDecoder, ImageFormat, Rgba};

const CACHE_BYTES: u64 = 4 * 1024 * 1024;

pub enum Output {
    Cached(Arc<RenderImage>),
    Frame(Arc<RenderImage>),
}

fn fits(width: u32, height: u32, frames: u64) -> bool {
    let frame_bytes = u64::from(width) * u64::from(height);
    frame_bytes.saturating_mul(4).saturating_mul(frames) <= CACHE_BYTES
}

fn cache_frames(bytes: &[u8], format: ImageFormat) -> Result<bool> {
    match format {
        ImageFormat::Gif => {
            let mut options = gif::DecodeOptions::new();
            options.skip_frame_decoding(true);
            let mut decoder = options.read_info(bytes)?;
            let (width, height) = (decoder.width().into(), decoder.height().into());
            let mut frames = 0;
            while decoder.next_frame_info()?.is_some() {
                frames += 1;
                if frames > 1 && !fits(width, height, frames) {
                    return Ok(false);
                }
            }
            Ok(true)
        }
        ImageFormat::WebP => {
            let decoder = image_webp::WebPDecoder::new(Cursor::new(bytes))?;
            let (width, height) = decoder.dimensions();
            Ok(decoder.num_frames() <= 1 || fits(width, height, decoder.num_frames().into()))
        }
        _ => Ok(true),
    }
}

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

/// The consumer returns false when playback ends. Its bounded channel paces
/// the decoder, including across loop boundaries.
pub fn play(bytes: &[u8], first_only: bool, mut emit: impl FnMut(Output) -> bool) -> Result<()> {
    let format = image::guess_format(bytes)?;
    if first_only || cache_frames(bytes, format)? {
        let count = if first_only { 1 } else { usize::MAX };
        let images = frames(bytes, format)?
            .take(count)
            .map(|frame| frame.map(bgra))
            .collect::<image::ImageResult<Vec<_>>>()?;
        ensure!(!images.is_empty(), "animation contains no frames");
        emit(Output::Cached(Arc::new(RenderImage::new(images))));
        return Ok(());
    }

    loop {
        let mut count = 0;
        for frame in frames(bytes, format)? {
            let image = Arc::new(RenderImage::new([bgra(frame?)]));
            count += 1;
            if !emit(Output::Frame(image)) {
                return Ok(());
            }
        }
        ensure!(count > 0, "animation contains no frames");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::codecs::gif::GifEncoder;
    use image::{Delay, RgbaImage};

    fn gif(side: u32) -> Vec<u8> {
        let mut bytes = vec![];
        let mut encoder = GifEncoder::new(&mut bytes);
        for i in 1..=2 {
            let pixels = RgbaImage::from_pixel(side, side, Rgba([i, 0, 0, 255]));
            encoder
                .encode_frame(Frame::from_parts(
                    pixels,
                    0,
                    0,
                    Delay::from_numer_denom_ms(u32::from(i) * 10, 1),
                ))
                .unwrap();
        }
        drop(encoder);
        bytes
    }

    #[test]
    fn small_animation_keeps_both_frames_and_their_delays() {
        play(&gif(2), false, |output| {
            let Output::Cached(image) = output else {
                panic!("expected cached playback")
            };
            assert_eq!(image.frame_count(), 2);
            assert_eq!(&image.as_bytes(1).unwrap()[..4], &[0, 0, 2, 255]);
            assert_eq!(image.delay(1).numer_denom_ms(), (20, 1));
            false
        })
        .unwrap();
    }

    #[test]
    fn large_animation_loops_in_order_and_stops_on_demand() {
        let bytes = gif(730);
        let mut colors = vec![];
        play(&bytes, false, |output| {
            let Output::Frame(image) = output else {
                panic!("expected streaming playback")
            };
            assert_eq!(image.frame_count(), 1);
            colors.push(image.as_bytes(0).unwrap()[2]);
            colors.len() < 3
        })
        .unwrap();
        assert_eq!(colors, [1, 2, 1]);
        play(&bytes, true, |output| {
            let Output::Cached(image) = output else {
                panic!("expected a still")
            };
            assert_eq!(image.frame_count(), 1);
            false
        })
        .unwrap();
    }
}
