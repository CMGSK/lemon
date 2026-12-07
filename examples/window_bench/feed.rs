//! A scrolling page at 60 frames a second.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use livekit::webrtc::prelude::I420Buffer;
use livekit::webrtc::video_source::VideoResolution;
use tokio::sync::mpsc;

use crate::content::ScrollingPage;

const FRAME_INTERVAL: Duration = Duration::from_nanos(1_000_000_000 / 60);

pub type Frames = mpsc::Receiver<I420Buffer>;

/// Frames the source made, whether or not the view kept up with them.
#[derive(Clone, Default)]
pub struct Fed(Arc<AtomicU64>);

impl Fed {
    pub fn count(&self) -> u64 {
        self.0.load(Ordering::Relaxed)
    }
}

/// Runs until `Frames` is dropped. A frame that comes while the last one is
/// still waiting is dropped, as a decoder's output is.
pub fn start(size: &VideoResolution) -> (Frames, Fed) {
    let (sender, frames) = mpsc::channel(1);
    let fed = Fed::default();
    let mut page = ScrollingPage::new(size);
    let counter = fed.clone();
    std::thread::Builder::new()
        .name("bench-feed".into())
        .spawn(move || {
            let mut next = Instant::now();
            loop {
                let frame = page.next_frame();
                counter.0.fetch_add(1, Ordering::Relaxed);
                if let Err(mpsc::error::TrySendError::Closed(_)) = sender.try_send(frame) {
                    return;
                }
                next += FRAME_INTERVAL;
                std::thread::sleep(next.saturating_duration_since(Instant::now()));
            }
        })
        .expect("spawn the feed");
    (frames, fed)
}
