//! The way the app showed a share before the stream surface: each frame is
//! converted to BGRA on the CPU and handed to GPUI as a new image.

use std::sync::Arc;

use gpui_kit::RenderImage;
use tokio::sync::watch;

use crate::feed::{Frames, Nv12FrameData};
use crate::runtime::RUNTIME;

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

fn render_image(frame: &Nv12FrameData) -> Option<Arc<RenderImage>> {
    let (width, height) = (frame.width, frame.height);
    let pixels = image::RgbaImage::from_raw(width, height, nv12_to_bgra(frame))?;
    Some(Arc::new(RenderImage::new([image::Frame::new(pixels)])))
}

fn nv12_to_bgra(frame: &Nv12FrameData) -> Vec<u8> {
    let (w, h) = (frame.width as usize, frame.height as usize);
    let (y_plane, uv_plane) = frame.nv12.split_at(w * h);
    let mut bgra = vec![0u8; w * h * 4];
    for row in 0..h {
        let y_row = &y_plane[row * w..(row + 1) * w];
        let uv_row = &uv_plane[(row / 2) * w..];
        let out_row = &mut bgra[row * w * 4..(row + 1) * w * 4];
        for col in 0..w {
            let y = (i32::from(y_row[col]) - 16).max(0) * 298;
            let uv_idx = (col / 2) * 2;
            let u = i32::from(uv_row[uv_idx]) - 128;
            let v = i32::from(uv_row[uv_idx + 1]) - 128;
            let dst = &mut out_row[col * 4..col * 4 + 4];
            dst[0] = ((y + 516 * u + 128) >> 8).clamp(0, 255) as u8;
            dst[1] = ((y - 100 * u - 208 * v + 128) >> 8).clamp(0, 255) as u8;
            dst[2] = ((y + 409 * v + 128) >> 8).clamp(0, 255) as u8;
            dst[3] = 255;
        }
    }
    bgra
}
