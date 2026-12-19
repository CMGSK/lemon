//! Still frames of the share, handed straight from the capture pipeline
//! without blocking or copying on the capture thread.

use std::sync::{Arc, Mutex};

use tokio::sync::{mpsc, oneshot};

use super::cpu::{CapturedFrame, FrameData};

/// A captured frame handed to preview consumers (`SelfView`, `PreviewUploader`).
/// Holds an `Arc<CapturedFrame>` so handing it off on the capture thread is a
/// single refcount bump with zero VRAM readback or pixel copy.
#[derive(Debug, Clone)]
pub struct PreviewFrame(Arc<CapturedFrame>);

impl PreviewFrame {
    pub fn from_captured(frame: Arc<CapturedFrame>) -> Self {
        Self(frame)
    }

    pub fn captured(&self) -> &CapturedFrame {
        &self.0
    }
}

type Request = oneshot::Sender<PreviewFrame>;

/// Asks the capture for a handle to its next frame.
#[derive(Debug, Clone)]
pub struct PreviewFrames(mpsc::Sender<Request>);

impl PreviewFrames {
    /// `None` once the capture ended, or when the frame could not be read.
    pub async fn next(&self) -> Option<PreviewFrame> {
        let (request, frame) = oneshot::channel();
        self.0.send(request).await.ok()?;
        frame.await.ok()
    }
}

/// Answers [`PreviewFrames`] with the frames passing through the capture.
#[derive(Clone)]
pub struct PreviewTap(Arc<Mutex<mpsc::Receiver<Request>>>);

pub fn channel() -> (PreviewFrames, PreviewTap) {
    let (requests, received) = mpsc::channel(4);
    (
        PreviewFrames(requests),
        PreviewTap(Arc::new(Mutex::new(received))),
    )
}

impl PreviewTap {
    /// Answers all waiting preview requests with `frame` in O(1) (`Arc::clone`).
    pub fn answer(&self, frame: &Arc<CapturedFrame>) {
        let Ok(mut rx) = self.0.lock() else {
            return;
        };
        let mut readable = None;
        while let Ok(request) = rx.try_recv() {
            if request.is_closed() {
                continue;
            }
            if *readable.get_or_insert_with(|| is_readable(frame)) {
                request
                    .send(PreviewFrame::from_captured(Arc::clone(frame)))
                    .ok();
            }
        }
    }
}

fn is_readable(frame: &CapturedFrame) -> bool {
    if frame.width == 0 || frame.height == 0 {
        return false;
    }
    match &frame.data {
        FrameData::Cpu(nv12) => {
            let stride_uv = frame.width.div_ceil(2) * 2;
            let Some(y_len) = (frame.width as usize).checked_mul(frame.height as usize) else {
                return false;
            };
            let Some(uv_len) = (stride_uv as usize).checked_mul(frame.height.div_ceil(2) as usize)
            else {
                return false;
            };
            nv12.len() >= y_len + uv_len
        }
        FrameData::Gpu { sample, .. } => sample.caps().is_some() && sample.buffer().is_some(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pattern(width: u32, height: u32) -> Arc<CapturedFrame> {
        let y_len = (width * height) as usize;
        let uv_len = (width.div_ceil(2) * 2 * height.div_ceil(2)) as usize;
        let mut nv12 = vec![0u8; y_len + uv_len];
        for (index, byte) in nv12[..y_len].iter_mut().enumerate() {
            *byte = (index % 251) as u8;
        }
        for pair in nv12[y_len..].as_chunks_mut::<2>().0 {
            pair[0] = 90;
            pair[1] = 200;
        }
        Arc::new(CapturedFrame {
            width,
            height,
            data: FrameData::Cpu(bytes::Bytes::from(nv12)),
        })
    }

    #[tokio::test]
    async fn answers_a_request_with_the_next_frame() {
        let (frames, tap) = channel();
        let source = pattern(34, 18);
        let next = tokio::spawn(async move { frames.next().await });
        while !next.is_finished() {
            tap.answer(&source);
            tokio::task::yield_now().await;
        }
        let frame = next.await.unwrap().expect("a handle to the frame");
        assert_eq!((frame.captured().width, frame.captured().height), (34, 18));
        assert_eq!(frame.captured().cpu_nv12(), source.cpu_nv12());
    }

    #[tokio::test]
    async fn an_unreadable_frame_answers_none() {
        let (frames, tap) = channel();
        let unreadable = Arc::new(CapturedFrame {
            width: 64,
            height: 64,
            data: FrameData::Cpu(bytes::Bytes::new()),
        });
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
