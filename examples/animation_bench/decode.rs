use std::io::Cursor;
use std::sync::Arc;
use std::sync::mpsc::SyncSender;

use anyhow::{Result, ensure};
use gpui_kit::{Image, ImageFormat, RenderImage, SvgRenderer, assets::AllAssets};
use image::codecs::{gif::GifDecoder, webp::WebPDecoder};
use image::{AnimationDecoder, Frame, Rgba};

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

fn frames(bytes: &[u8]) -> Result<image::Frames<'_>> {
    let source = Cursor::new(bytes);
    Ok(match image::guess_format(bytes)? {
        image::ImageFormat::Gif => GifDecoder::new(source)?.into_frames(),
        image::ImageFormat::WebP => {
            let mut decoder = WebPDecoder::new(source)?;
            decoder.set_background_color(Rgba([0; 4]))?;
            decoder.into_frames()
        }
        other => anyhow::bail!("unsupported animation {other:?}"),
    })
}

fn bgra(mut frame: Frame) -> Frame {
    for pixel in frame.buffer_mut().chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    frame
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
    for frame in frames(&bytes)? {
        let frame = bgra(frame?);
        ensure!(count < expected.frame_count());
        let size = expected.size(count);
        ensure!(frame.buffer().dimensions() == (size.width.0 as u32, size.height.0 as u32));
        ensure!(expected.as_bytes(count) == Some(frame.buffer().as_raw().as_slice()));
        ensure!(expected.delay(count) == frame.delay());
        count += 1;
    }
    ensure!(count > 0 && count == expected.frame_count());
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
            for frame in frames(&bytes)? {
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
