//! A scrolling page at 60 frames a second.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use tokio::sync::mpsc;

use crate::VideoResolution;
use crate::content::ScrollingPage;

const FRAME_INTERVAL: Duration = Duration::from_nanos(1_000_000_000 / 60);

pub struct Nv12FrameData {
    pub width: u32,
    pub height: u32,
    pub nv12: Vec<u8>,
}

pub type Frames = mpsc::Receiver<Nv12FrameData>;

#[derive(Clone, Default)]
pub struct Fed(Arc<AtomicU64>);

impl Fed {
    pub fn count(&self) -> u64 {
        self.0.load(Ordering::Relaxed)
    }
}

pub fn start(size: &VideoResolution) -> (Frames, Fed) {
    let (sender, frames) = mpsc::channel(1);
    let fed = Fed::default();
    let (width, height) = (size.width, size.height);
    let mut page = ScrollingPage::new(width, height);
    let counter = fed.clone();
    std::thread::Builder::new()
        .name("bench-feed".into())
        .spawn(move || {
            let mut next = Instant::now();
            loop {
                let frame = Nv12FrameData {
                    width,
                    height,
                    nv12: page.next_frame(),
                };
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
