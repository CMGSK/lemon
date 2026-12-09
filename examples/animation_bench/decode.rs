#[path = "../../src/animation/decode.rs"]
mod animation;

use animation::{bgra, frames};
use std::sync::Arc;
use std::sync::mpsc::SyncSender;

use anyhow::{Result, ensure};
use gpui_kit::{Image, ImageFormat, RenderImage, SvgRenderer, assets::AllAssets};
use image::Frame;

pub enum Pixels {
    Cached(Arc<RenderImage>, usize),
    Streamed(Frame),
}

impl Pixels {
    pub fn delay(&self) -> std::time::Duration {
        match self {
            Self::Cached(image, index) => image.delay(*index),
            Self::Streamed(frame) => frame.delay(),
        }
        .into()
    }
}

fn cached(bytes: Vec<u8>) -> Result<Arc<RenderImage>> {
    let format = match image::guess_format(&bytes)? {
        image::ImageFormat::Gif => ImageFormat::Gif,
        image::ImageFormat::WebP => ImageFormat::Webp,
        other => anyhow::bail!("unsupported animation {other:?}"),
    };
    Image::from_bytes(format, bytes).to_image_data(SvgRenderer::new(Arc::new(AllAssets)))
}

pub fn verify(bytes: Vec<u8>) -> Result<usize> {
    let expected = cached(bytes.clone())?;
    let mut count = 0;
    for frame in frames(&bytes, image::guess_format(&bytes)?)? {
        let frame = bgra(frame?);
        ensure!(count < expected.frame_count());
        let size = expected.size(count);
        ensure!(frame.buffer().dimensions() == (size.width.0 as u32, size.height.0 as u32));
        ensure!(expected.as_bytes(count) == Some(frame.buffer().as_raw().as_slice()));
        ensure!(expected.delay(count) == frame.delay());
        count += 1;
    }
    ensure!(count > 0 && count == expected.frame_count());
    // Also verify the app's cache decision and the streaming loop boundary.
    let mut matched = 0;
    let mut correct = true;
    animation::play(&bytes, false, |output| {
        let image = match output {
            animation::Output::Frame(image) | animation::Output::Cached(image) => image,
        };
        for index in 0..image.frame_count() {
            let original = matched % count;
            correct &= expected.as_bytes(original) == image.as_bytes(index)
                && expected.delay(original) == image.delay(index);
            matched += 1;
        }
        correct && matched <= count
    })?;
    ensure!(correct && matched >= count);
    Ok(count)
}

pub fn produce(
    bytes: Vec<u8>,
    streaming: bool,
    loops: usize,
    sender: SyncSender<Pixels>,
) -> Result<()> {
    if streaming {
        for _ in 0..loops {
            for frame in frames(&bytes, image::guess_format(&bytes)?)? {
                sender.send(Pixels::Streamed(bgra(frame?)))?;
            }
        }
    } else {
        let image = cached(bytes)?;
        for _ in 0..loops {
            for index in 0..image.frame_count() {
                sender.send(Pixels::Cached(image.clone(), index))?;
            }
        }
    }
    Ok(())
}
