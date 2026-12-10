//! Our share as it goes out, moving on our own tile while the tile is drawn.

use std::sync::Arc;
use std::time::Duration;

use gpui_kit::{AppContext as _, Context, RenderImage, Task};
use livekit::webrtc::prelude::I420Buffer;
use tokio::sync::Notify;

use super::frame_pixels;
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
                let image = cx
                    .background_spawn(async move { render_image(frame) })
                    .await;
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

fn render_image(mut frame: I420Buffer) -> RenderImage {
    RenderImage::new([image::Frame::new(frame_pixels::bgra(&mut frame, MAX_SIDE))])
}
