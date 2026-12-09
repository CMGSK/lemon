#[path = "../../src/animation/decode/mod.rs"]
mod animation;
#[path = "../../src/animation/decode/reference.rs"]
mod reference;

use std::sync::Arc;
use std::sync::mpsc::SyncSender;
use std::time::{Duration, Instant};

use anyhow::{Result, ensure};
use gpui_kit::{Image, ImageFormat, RenderImage, SvgRenderer, assets::AllAssets};
use image::Frame;
use serde_json::{Value, json};

pub enum Pixels {
    Cached(Arc<RenderImage>, usize),
    Streamed(Frame),
}

impl Pixels {
    pub fn delay(&self) -> Duration {
        match self {
            Self::Cached(image, index) => image.delay(*index),
            Self::Streamed(frame) => frame.delay(),
        }
        .into()
    }
}

fn format(bytes: &[u8]) -> Result<image::ImageFormat> {
    Ok(image::guess_format(bytes)?)
}

fn cached(bytes: Vec<u8>) -> Result<Arc<RenderImage>> {
    let format = match format(&bytes)? {
        image::ImageFormat::Gif => ImageFormat::Gif,
        image::ImageFormat::WebP => ImageFormat::Webp,
        other => anyhow::bail!("unsupported animation {other:?}"),
    };
    Image::from_bytes(format, bytes).to_image_data(SvgRenderer::new(Arc::new(AllAssets)))
}

/// GPUI's own decode, with the browser delay clamp `play` applies.
fn clamped(delay: image::Delay) -> Duration {
    let delay = Duration::from(delay);
    if delay <= Duration::from_millis(10) {
        Duration::from_millis(100)
    } else {
        delay
    }
}

/// Whether two pixel buffers agree within `tolerance` per channel.
fn close(a: &[u8], b: &[u8], tolerance: u8) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.abs_diff(*b) <= tolerance)
}

pub fn verify(bytes: Vec<u8>) -> Result<usize> {
    let expected = cached(bytes.clone())?;
    // libwebp keeps colors that image-webp's blending rounds down by one.
    let tolerance = u8::from(format(&bytes)? == image::ImageFormat::WebP);
    let old = reference::frames(&bytes, format(&bytes)?)?;
    let mut count = 0;
    let mut previous: Option<image::RgbaImage> = None;
    let mut regions = vec![];
    for (frame, old) in animation::frames(&bytes, format(&bytes)?)?.zip(old) {
        let (frame, old) = (frame?, reference::bgra(old?));
        let pixels = frame.image.buffer();
        ensure!(count < expected.frame_count());
        let size = expected.size(count);
        ensure!(pixels.dimensions() == (size.width.0 as u32, size.height.0 as u32));
        ensure!(
            expected
                .as_bytes(count)
                .is_some_and(|bytes| close(bytes, pixels, tolerance))
        );
        ensure!(
            close(old.buffer(), pixels, tolerance)
                && clamped(old.delay()) == Duration::from(frame.image.delay())
        );
        ensure!(clamped(expected.delay(count)) == Duration::from(frame.image.delay()));
        if let Some(previous) = &previous {
            let dirty = frame.dirty;
            for (x, y, pixel) in pixels.enumerate_pixels() {
                let inside = (dirty.left().0..dirty.right().0).contains(&(x as i32))
                    && (dirty.top().0..dirty.bottom().0).contains(&(y as i32));
                ensure!(
                    inside || pixel == previous.get_pixel(x, y),
                    "frame {count} changed outside {dirty:?}"
                );
            }
        }
        previous = Some(pixels.clone());
        regions.push(frame.dirty);
        count += 1;
    }
    ensure!(count > 0 && count == expected.frame_count());
    // Also verify the app's cache decision and the streaming loop boundary.
    let mut matched = 0;
    let mut correct = true;
    animation::play(&bytes, false, |output| {
        let image = match output {
            animation::Output::Frame { image, dirty } => {
                correct &= dirty == regions[matched % count];
                image
            }
            animation::Output::Cached(image) => image,
        };
        for index in 0..image.frame_count() {
            let original = matched % count;
            correct &= expected
                .as_bytes(original)
                .zip(image.as_bytes(index))
                .is_some_and(|(a, b)| close(a, b, tolerance))
                && clamped(expected.delay(original)) == Duration::from(image.delay(index));
            matched += 1;
        }
        correct && matched <= count
    })?;
    ensure!(correct && matched >= count);
    Ok(count)
}

/// Times whole decode passes, alternating the `image` crate path and the
/// direct path, and reports per-frame milliseconds for each.
pub fn compare(bytes: Vec<u8>, runs: usize) -> Result<Value> {
    let format = format(&bytes)?;
    let old = || -> Result<usize> {
        let mut count = 0;
        for frame in reference::frames(&bytes, format)? {
            std::hint::black_box(reference::bgra(frame?));
            count += 1;
        }
        Ok(count)
    };
    let new = || -> Result<usize> {
        let mut count = 0;
        for frame in animation::frames(&bytes, format)? {
            std::hint::black_box(frame?);
            count += 1;
        }
        Ok(count)
    };
    let frames = new()?;
    ensure!(old()? == frames);
    let (mut old_ms, mut new_ms) = (vec![], vec![]);
    for run in 0..runs {
        for is_old in if run % 2 == 0 {
            [true, false]
        } else {
            [false, true]
        } {
            let start = Instant::now();
            ensure!(if is_old { old()? } else { new()? } == frames);
            let per_frame = start.elapsed().as_secs_f64() * 1000. / frames as f64;
            if is_old {
                old_ms.push(per_frame)
            } else {
                new_ms.push(per_frame)
            }
        }
    }
    let (mut dirty, mut canvas) = (0., 0.);
    for frame in animation::frames(&bytes, format)? {
        let frame = frame?;
        let (width, height) = frame.image.buffer().dimensions();
        dirty += f64::from(frame.dirty.size.width.0 * frame.dirty.size.height.0);
        canvas += f64::from(width * height);
    }
    let summary = |mut times: Vec<f64>| {
        times.sort_by(f64::total_cmp);
        json!({ "median_ms": times[times.len() / 2], "min_ms": times[0], "max_ms": times[times.len() - 1] })
    };
    Ok(json!({
        "frames": frames, "runs": runs, "old": summary(old_ms), "new": summary(new_ms),
        "dirty_percent": dirty / canvas * 100.,
    }))
}

pub fn produce(
    bytes: Vec<u8>,
    streaming: bool,
    loops: usize,
    sender: SyncSender<Pixels>,
) -> Result<()> {
    if streaming {
        for _ in 0..loops {
            for frame in animation::frames(&bytes, format(&bytes)?)? {
                sender.send(Pixels::Streamed(frame?.image))?;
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
