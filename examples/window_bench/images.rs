//! The way the app showed a share before the stream surface: each frame is
//! converted to BGRA on the CPU and handed to GPUI as a new image.

use std::sync::Arc;

use gpui_kit::RenderImage;
use livekit::webrtc::native::yuv_helper;
use livekit::webrtc::prelude::{I420Buffer, VideoBuffer as _};
use tokio::sync::watch;

use crate::feed::Frames;
use crate::runtime::RUNTIME;

/// Converts every frame as it comes, until the receiver is dropped.
pub fn forward(mut frames: Frames) -> watch::Receiver<Option<Arc<RenderImage>>> {
    let (sender, images) = watch::channel(None);
    RUNTIME.spawn(async move {
        while let Some(frame) = frames.recv().await {
            let Some(image) = render_image(&frame) else {
                continue;
            };
            if sender.send(Some(image)).is_err() {
                return;
            }
        }
    });
    images
}

fn render_image(i420: &I420Buffer) -> Option<Arc<RenderImage>> {
    let (width, height) = (i420.width(), i420.height());
    let pixels = image::RgbaImage::from_raw(width, height, i420_to_bgra(i420))?;
    Some(Arc::new(RenderImage::new([image::Frame::new(pixels)])))
}

/// GPUI stores render images as BGRA, which libyuv calls ARGB.
fn i420_to_bgra(buffer: &I420Buffer) -> Vec<u8> {
    let (width, height) = (buffer.width(), buffer.height());
    let (stride_y, stride_u, stride_v) = buffer.strides();
    let (y, u, v) = buffer.data();
    let mut bgra = vec![0; width as usize * height as usize * 4];
    yuv_helper::i420_to_argb(
        y,
        stride_y,
        u,
        stride_u,
        v,
        stride_v,
        &mut bgra,
        width * 4,
        width as i32,
        height as i32,
    );
    bgra
}
