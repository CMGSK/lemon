//! Still frames of the share, taken from the frames it publishes, for the
//! preview shown to those not watching it.

use livekit::webrtc::prelude::{I420Buffer, VideoBuffer};
use livekit::webrtc::video_frame::native::{NativeBuffer, VideoFrameBufferExt as _};
use tokio::sync::{mpsc, oneshot};
#[cfg(target_os = "linux")]
use webrtc_sys::video_frame_buffer::ffi::read_dmabuf_i420;

type Request = oneshot::Sender<I420Buffer>;

/// Asks the capture for a copy of its next frame.
#[derive(Debug, Clone)]
pub struct PreviewFrames(mpsc::UnboundedSender<Request>);

impl PreviewFrames {
    /// `None` once the capture ended, or when the frame could not be read.
    pub async fn next(&self) -> Option<I420Buffer> {
        let (request, frame) = oneshot::channel();
        self.0.send(request).ok()?;
        frame.await.ok()
    }
}

/// Answers [`PreviewFrames`] with the frames passing through the capture.
pub struct PreviewTap(mpsc::UnboundedReceiver<Request>);

pub fn channel() -> (PreviewFrames, PreviewTap) {
    let (requests, received) = mpsc::unbounded_channel();
    (PreviewFrames(requests), PreviewTap(received))
}

impl PreviewTap {
    /// Copies `buffer` for the oldest request still waiting, if any.
    pub fn answer(&mut self, buffer: &dyn VideoBuffer) {
        while let Ok(request) = self.0.try_recv() {
            if request.is_closed() {
                continue;
            }
            if let Some(frame) = copy(buffer) {
                request.send(frame).ok();
            }
            return;
        }
    }
}

/// `None` for a buffer the CPU cannot read, such as a GPU surface whose
/// readback failed.
fn copy(buffer: &dyn VideoBuffer) -> Option<I420Buffer> {
    if let Some(native) = buffer.as_native() {
        return read_native(native);
    }
    Some(buffer.as_i420()?.to_i420())
}

#[cfg(target_os = "linux")]
fn read_native(native: &NativeBuffer) -> Option<I420Buffer> {
    let fd = native.get_dmabuf_fd()?;
    let (width, height) = (native.width(), native.height());
    let mut frame = I420Buffer::new(width, height);
    let (stride_y, stride_u, stride_v) = frame.strides();
    let (y, u, v) = frame.data_mut();
    let read = read_dmabuf_i420(
        fd,
        width as i32,
        height as i32,
        y,
        stride_y as i32,
        u,
        stride_u as i32,
        v,
        stride_v as i32,
    );
    read.then_some(frame)
}

#[cfg(not(target_os = "linux"))]
fn read_native(_: &NativeBuffer) -> Option<I420Buffer> {
    None
}

#[cfg(test)]
mod tests {
    use std::os::fd::AsRawFd as _;

    use livekit::webrtc::prelude::VideoResolution;
    use livekit::webrtc::video_frame::native::DmaBufPixelFormat;

    use super::*;

    fn pattern(width: u32, height: u32) -> I420Buffer {
        let mut frame = I420Buffer::new(width, height);
        let (y, u, v) = frame.data_mut();
        for (index, byte) in y.iter_mut().enumerate() {
            *byte = (index % 251) as u8;
        }
        u.fill(90);
        v.fill(200);
        frame
    }

    #[tokio::test]
    async fn answers_a_request_with_the_next_frame() {
        let (frames, mut tap) = channel();
        let source = pattern(33, 17);
        let next = tokio::spawn(async move { frames.next().await });
        while !next.is_finished() {
            tap.answer(&source);
            tokio::task::yield_now().await;
        }
        let frame = next.await.unwrap().expect("a copy of the frame");
        assert_eq!((frame.width(), frame.height()), (33, 17));
        assert_eq!(frame.data(), source.data());
    }

    #[tokio::test]
    async fn an_unreadable_frame_answers_none() {
        let (frames, mut tap) = channel();
        // Not a VA-API surface, so only Jetson could map it.
        let file = std::fs::File::open("/dev/null").unwrap();
        let unreadable = NativeBuffer::from_dmabuf(
            file.as_raw_fd(),
            VideoResolution {
                width: 64,
                height: 64,
            },
            DmaBufPixelFormat::NV12,
        );
        let next = tokio::spawn(async move { frames.next().await });
        while !next.is_finished() {
            tap.answer(&unreadable);
            tokio::task::yield_now().await;
        }
        assert!(next.await.unwrap().is_none());
    }

    #[tokio::test]
    async fn ends_with_the_capture() {
        let (frames, tap) = channel();
        drop(tap);
        assert!(frames.next().await.is_none());
    }
}
