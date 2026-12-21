//! Play a remote animation while its element is present. GPUI's normal
//! image loader keeps every decoded frame, even for long animations.

use std::io::Cursor;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Result, ensure};
use gpui_kit::http_client::{AsyncBody, Inner};
use gpui_kit::{App, Context, ElementId, ImageCacheError, RenderImage, SharedString, Task, Window};
use image::codecs::{gif::GifDecoder, webp::WebPDecoder};
use image::{AnimationDecoder, Frame, ImageDecoder, ImageFormat};
use tokio::sync::mpsc;

type Loaded = Result<Arc<RenderImage>, ImageCacheError>;

struct Playback {
    current: Option<Loaded>,
    _task: Task<()>,
}

pub fn frame(
    key: ElementId,
    url: &SharedString,
    window: &mut Window,
    cx: &mut App,
) -> Option<Loaded> {
    let state =
        window.use_keyed_state((key, url.clone()), cx, |_, cx| Playback::new(url, true, cx));
    state.read(cx).current.clone()
}

/// A direct GIF has no proxy to supply a static thumbnail.
pub fn still(
    key: ElementId,
    url: &SharedString,
    window: &mut Window,
    cx: &mut App,
) -> Option<Loaded> {
    let state = window.use_keyed_state((key, url.clone()), cx, |_, cx| {
        Playback::new(url, false, cx)
    });
    state.read(cx).current.clone()
}

impl Playback {
    fn new(url: &str, play: bool, cx: &mut Context<Self>) -> Self {
        cx.on_release(|this, cx| {
            if let Some(Ok(image)) = this.current.take() {
                cx.drop_image(image, None);
            }
        })
        .detach();
        let request = cx.http_client().get(url, AsyncBody::empty(), true);
        let task = cx.spawn(async move |this, cx| {
            let (tx, mut rx) = mpsc::channel(1);
            // ImageClient supplies a shared byte buffer from disk or HTTP.
            // Dropping the element cancels the request or closes the queue,
            // unblocking the decoder even if the last frame has a long delay.
            if let Ok(response) = request.await
                && response.status().is_success()
                && let Inner::Bytes(bytes) = response.into_body().0
                && bytes.get_ref().len() <= 32 * 1024 * 1024
            {
                // The decoder blocks on the queue for as long as the animation
                // plays, so it gets a thread of its own. If none can start, the
                // queue closes with the closure and the element shows an error.
                let _ = std::thread::Builder::new()
                    .name("animation-decode".into())
                    .spawn(move || decode(bytes.get_ref(), play, tx));
            } else {
                drop(tx);
            }
            while let Some(frame) = rx.recv().await {
                let delay = Duration::from(frame.delay()).max(Duration::from_millis(10));
                let image = Arc::new(RenderImage::new([frame]));
                if this
                    .update(cx, |this, cx| {
                        if let Some(Ok(old)) = this.current.replace(Ok(image)) {
                            cx.drop_image(old, None);
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
                cx.background_executor().timer(delay).await;
            }
            let _ = this.update(cx, |this, cx| {
                if this.current.is_none() {
                    this.current = Some(Err(anyhow::anyhow!("could not load animation").into()));
                    cx.notify();
                }
            });
        });
        Self {
            current: None,
            _task: task,
        }
    }
}

fn frames(bytes: &[u8]) -> Result<image::Frames<'_>> {
    let reader = Cursor::new(bytes);
    // Keep GPUI's per-canvas upper bound, including for unproxied originals.
    let mut limits = image::Limits::no_limits();
    const MAX_FRAME: u64 = 128 * 1024 * 1024;
    match image::guess_format(bytes)? {
        ImageFormat::Gif => {
            let mut decoder = GifDecoder::new(reader)?;
            ensure!(decoder.total_bytes() <= MAX_FRAME);
            limits.max_alloc = Some(decoder.total_bytes() * 2 + MAX_FRAME);
            decoder.set_limits(limits)?;
            Ok(decoder.into_frames())
        }
        ImageFormat::WebP => {
            let decoder = WebPDecoder::new(reader)?;
            let (w, h) = decoder.dimensions();
            ensure!(u64::from(w) * u64::from(h) <= MAX_FRAME / 4);
            if !decoder.has_animation() {
                let pixels = image::DynamicImage::from_decoder(decoder)?.into_rgba8();
                return Ok(image::Frames::new(Box::new(std::iter::once(Ok(
                    Frame::new(pixels),
                )))));
            }
            Ok(decoder.into_frames())
        }
        _ => anyhow::bail!("unsupported animation"),
    }
}

fn decode(bytes: &[u8], play: bool, tx: mpsc::Sender<Frame>) -> Result<()> {
    loop {
        let mut count = 0;
        for frame in frames(bytes)? {
            let mut frame = frame?;
            for pixel in frame.buffer_mut().as_chunks_mut::<4>().0 {
                pixel.swap(0, 2);
            }
            if tx.blocking_send(frame).is_err() || !play {
                return Ok(());
            }
            count += 1;
        }
        if count <= 1 {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage, codecs::gif::GifEncoder};

    #[test]
    fn loops_in_bgra_order_until_the_view_goes_away() {
        let mut data = Vec::new();
        let colors = [[255, 0, 0, 255], [0, 0, 255, 255]];
        GifEncoder::new(&mut data)
            .encode_frames(colors.map(|pixel| Frame::new(RgbaImage::from_pixel(1, 1, Rgba(pixel)))))
            .unwrap();
        let (tx, mut rx) = mpsc::channel(1);
        decode(&data, false, tx).unwrap();
        assert!(rx.blocking_recv().is_some());
        assert!(rx.blocking_recv().is_none());

        let (tx, mut rx) = mpsc::channel(1);
        let worker = std::thread::spawn(move || decode(&data, true, tx));
        for expected in [colors[1], colors[0], colors[1]] {
            let frame = rx.blocking_recv().unwrap();
            assert_eq!(frame.buffer().as_raw(), &expected);
        }
        drop(rx);
        worker.join().unwrap().unwrap();
    }
}
