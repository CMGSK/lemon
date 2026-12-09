//! Decodes chat animations into BGRA frames, the layout GPUI textures take.
mod area;
mod gif_frames;
#[cfg(test)]
mod reference;
#[cfg(test)]
mod tests;
mod webp_frames;

use std::io::Cursor;
use std::sync::Arc;

use anyhow::{Result, ensure};
use gpui_kit::{Bounds, DevicePixels, RenderImage};
use image::{Delay, ImageFormat};

use area::Area;

const CACHE_BYTES: u64 = 4 * 1024 * 1024;
/// The largest canvas `image`'s default limits allowed.
const MAX_CANVAS_BYTES: u64 = 512 * 1024 * 1024;

pub enum Output {
    Cached(Arc<RenderImage>),
    /// The whole canvas, and the region that differs from the frame emitted
    /// before it. The region may be empty.
    Frame {
        image: Arc<RenderImage>,
        #[allow(dead_code, reason = "read once the stream uploads only dirty regions")]
        dirty: Bounds<DevicePixels>,
    },
}

/// One BGRA canvas, and the region that differs from the previous frame of
/// the same pass. A pass's first frame is dirty everywhere.
pub struct Frame {
    pub image: image::Frame,
    pub dirty: Bounds<DevicePixels>,
}

/// Browsers play a frame delay of 10 ms or less as 100 ms.
fn delay(ms: u32) -> Delay {
    Delay::from_numer_denom_ms(if ms <= 10 { 100 } else { ms }, 1)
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

pub type Frames<'a> = Box<dyn Iterator<Item = Result<Frame>> + 'a>;

pub fn frames(bytes: &[u8], format: ImageFormat) -> Result<Frames<'_>> {
    match format {
        ImageFormat::Gif => Ok(Box::new(gif_frames::Frames::new(bytes)?)),
        ImageFormat::WebP => Ok(Box::new(webp_frames::Frames::new(bytes)?)),
        _ => still(bytes),
    }
}

fn still(bytes: &[u8]) -> Result<Frames<'static>> {
    let mut pixels = image::load_from_memory(bytes)?.into_rgba8();
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let dirty = Area::canvas(pixels.width() as usize, pixels.height() as usize).bounds();
    let image = image::Frame::new(pixels);
    Ok(Box::new(std::iter::once(Ok(Frame { image, dirty }))))
}

/// The consumer returns false when playback ends. Its bounded channel paces
/// the decoder, including across loop boundaries.
pub fn play(bytes: &[u8], first_only: bool, mut emit: impl FnMut(Output) -> bool) -> Result<()> {
    let format = image::guess_format(bytes)?;
    if first_only || cache_frames(bytes, format)? {
        let count = if first_only { 1 } else { usize::MAX };
        let images = frames(bytes, format)?
            .take(count)
            .map(|frame| frame.map(|frame| frame.image))
            .collect::<Result<Vec<_>>>()?;
        ensure!(!images.is_empty(), "animation contains no frames");
        emit(Output::Cached(Arc::new(RenderImage::new(images))));
        return Ok(());
    }

    loop {
        let mut count = 0;
        for frame in frames(bytes, format)? {
            let Frame { image, dirty } = frame?;
            count += 1;
            let image = Arc::new(RenderImage::new([image]));
            if !emit(Output::Frame { image, dirty }) {
                return Ok(());
            }
        }
        ensure!(count > 0, "animation contains no frames");
    }
}
