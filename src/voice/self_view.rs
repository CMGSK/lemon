//! Our share as it goes out, moving on our own tile while the tile is drawn.

use std::sync::Arc;
use std::time::Duration;

use gpui_kit::{AppContext as _, Context, RenderImage, Task};
use livekit::webrtc::native::yuv_helper;
use livekit::webrtc::prelude::{I420Buffer, VideoBuffer as _};
use tokio::sync::Notify;

use super::preview_image::fit;
use super::screen_capture::PreviewFrames;

/// A tile is small, so this is plenty sharp.
const MAX_SIDE: u32 = 960;
const FRAME_INTERVAL: Duration = Duration::from_millis(1000 / 30);

#[derive(Default)]
pub struct SelfView {
    image: Option<Arc<RenderImage>>,
    /// Holds a permit once the latest frame was drawn and another is wanted.
    wanted: Arc<Notify>,
    _frames: Option<Task<()>>,
}

impl SelfView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        cx.on_release(|this, cx| {
            if let Some(image) = this.image.take() {
                cx.drop_image(image, None);
            }
        })
        .detach();
        Self::default()
    }

    /// The latest frame, kept while no more are wanted.
    pub fn image(&self) -> Option<Arc<RenderImage>> {
        self.image.clone()
    }

    /// Asks for the frame after the one shown. Called as the tile draws, so
    /// frames stop while it isn't drawn, or is drawn as paused.
    pub fn want_next(&self) {
        self.wanted.notify_one();
    }

    pub fn start(&mut self, frames: PreviewFrames, cx: &mut Context<Self>) {
        let wanted = self.wanted.clone();
        self._frames = Some(cx.spawn(async move |this, cx| {
            loop {
                wanted.notified().await;
                let Some(frame) = frames.next().await else {
                    return;
                };
                let image = cx.background_spawn(async move { bgra(frame) }).await;
                if this.update(cx, |this, cx| this.show(image, cx)).is_err() {
                    return;
                }
                cx.background_executor().timer(FRAME_INTERVAL).await;
            }
        }));
    }

    pub fn stop(&mut self, cx: &mut Context<Self>) {
        self._frames = None;
        if let Some(image) = self.image.take() {
            cx.drop_image(image, None);
            cx.notify();
        }
    }

    fn show(&mut self, image: RenderImage, cx: &mut Context<Self>) {
        if let Some(previous) = self.image.replace(Arc::new(image)) {
            cx.drop_image(previous, None);
        }
        cx.notify();
    }
}

/// `frame` shrunk to fit a tile, in the BGRA GPUI draws.
fn bgra(mut frame: I420Buffer) -> RenderImage {
    let (width, height) = fit(frame.width(), frame.height(), MAX_SIDE);
    let scaled = frame.scale(width as i32, height as i32);
    let (stride_y, stride_u, stride_v) = scaled.strides();
    let (y, u, v) = scaled.data();
    let mut pixels = image::RgbaImage::new(width, height);
    // libyuv's ARGB is B, G, R, A in memory.
    yuv_helper::i420_to_argb(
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
    RenderImage::new([image::Frame::new(pixels)])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voice::preview_image;

    #[test]
    fn shrinks_a_frame_to_a_tile_in_bgra() {
        let image = bgra(preview_image::tests::frame(1920, 1080, [220, 30, 30]));
        let size = image.size(0);
        assert_eq!((size.width.0, size.height.0), (960, 540));
        let bytes = image.as_bytes(0).expect("one frame");
        let center = (270 * 960 + 480) * 4;
        let [b, g, r, _] = bytes[center..center + 4] else {
            unreachable!()
        };
        assert!(r > 180 && g < 70 && b < 70, "{r} {g} {b}");
    }
}
