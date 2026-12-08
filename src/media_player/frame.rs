use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use gstreamer_video as gst_video;
use gstreamer_video::prelude::*;

/// A decoded BGRA frame, still in the buffer the pipeline drew it into.
/// Its pixels are copied only if it reaches the screen.
pub struct Frame(gst_video::VideoFrame<gst_video::video_frame::Readable>);

/// The newest frame, overwritten by the decoder and taken by the UI.
#[derive(Default)]
pub struct FrameSlot {
    frame: Mutex<Option<Frame>>,
    waiting: AtomicBool,
}

impl FrameSlot {
    /// Stores `frame`, and returns whether the UI needs a wakeup because it
    /// took the previous one already.
    pub fn put(&self, frame: Frame) -> bool {
        *self.frame.lock().unwrap_or_else(|e| e.into_inner()) = Some(frame);
        !self.waiting.swap(true, Ordering::AcqRel)
    }

    pub fn take(&self) -> Option<Frame> {
        self.waiting.store(false, Ordering::Release);
        self.frame.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
}

impl Frame {
    pub fn new(frame: gst_video::VideoFrame<gst_video::video_frame::Readable>) -> Self {
        Self(frame)
    }

    pub fn width(&self) -> u32 {
        self.0.width()
    }

    pub fn height(&self) -> u32 {
        self.0.height()
    }

    /// The rows as mapped, and the bytes from one row's start to the next.
    pub fn rows(&self) -> Option<(&[u8], u32)> {
        let stride = u32::try_from(*self.0.plane_stride().first()?).ok()?;
        let length = stride as usize * (self.height() as usize).saturating_sub(1)
            + self.width() as usize * 4;
        let data = self.0.plane_data(0).ok()?;
        Some((data.get(..length)?, stride))
    }

    /// The pixels with the rows' padding left out.
    pub fn packed(&self) -> Option<Vec<u8>> {
        let (data, stride) = self.rows()?;
        let row = self.width() as usize * 4;
        if stride as usize == row {
            return Some(data.to_vec());
        }
        let mut pixels = Vec::with_capacity(row * self.height() as usize);
        for line in data.chunks(stride as usize) {
            pixels.extend_from_slice(line.get(..row)?);
        }
        Some(pixels)
    }

    pub fn to_render_image(&self) -> Option<gpui_kit::RenderImage> {
        let pixels = image::RgbaImage::from_raw(self.width(), self.height(), self.packed()?)?;
        Some(gpui_kit::RenderImage::new([image::Frame::new(pixels)]))
    }
}
