//! Hands captured NV12 frames to the share, creating a new latest-frame video
//! source on the first frame and again whenever the resolution setting changes.

use std::sync::{Arc, Mutex};

use tokio::sync::{mpsc, watch};

use super::CaptureEvent;
use super::cpu::CapturedFrame;
use super::preview_frames::PreviewTap;
use crate::voice::share_settings::{Resolution, ShareSettings};
use crate::voice::types::VideoResolution;

/// A pure-Rust latest-frame video source.
#[derive(Clone, Debug)]
pub struct LocalVideoSource {
    resolution: VideoResolution,
    frames: watch::Sender<Option<Arc<CapturedFrame>>>,
}

impl LocalVideoSource {
    pub fn new(resolution: VideoResolution) -> Self {
        let (frames, _) = watch::channel(None);
        Self { resolution, frames }
    }

    pub fn resolution(&self) -> VideoResolution {
        self.resolution
    }

    pub fn push(&self, frame: Arc<CapturedFrame>) {
        self.frames.send_replace(Some(frame));
    }

    pub fn subscribe(&self) -> watch::Receiver<Option<Arc<CapturedFrame>>> {
        self.frames.subscribe()
    }
}

/// Thread-safe handle for delivering converted frames from either the PipeWire
/// thread (CPU fallback) or GStreamer's `vapostproc` streaming thread (GPU).
#[derive(Clone)]
pub struct FrameSink {
    events: mpsc::UnboundedSender<CaptureEvent>,
    source: Arc<Mutex<Option<(Resolution, LocalVideoSource)>>>,
    preview: PreviewTap,
}

impl FrameSink {
    /// `frame` was scaled for `resolution`.
    pub fn send(&self, resolution: Resolution, frame: CapturedFrame) {
        let size = VideoResolution {
            width: frame.width,
            height: frame.height,
        };
        let mut slot = self.source.lock().unwrap();
        let source = match &*slot {
            Some((made_for, source)) if *made_for == resolution && source.resolution() == size => {
                source.clone()
            }
            _ => {
                let source = LocalVideoSource::new(size);
                self.events
                    .send(CaptureEvent::Started(resolution, source.clone()))
                    .ok();
                *slot = Some((resolution, source.clone()));
                source
            }
        };
        drop(slot);
        let frame = Arc::new(frame);
        self.preview.answer(&frame);
        source.push(frame);
    }
}

pub struct Publisher {
    sink: FrameSink,
    settings: watch::Receiver<ShareSettings>,
    ended: bool,
}

impl Publisher {
    pub fn new(
        events: mpsc::UnboundedSender<CaptureEvent>,
        settings: watch::Receiver<ShareSettings>,
        preview: PreviewTap,
    ) -> Self {
        Self {
            sink: FrameSink {
                events,
                source: Arc::new(Mutex::new(None)),
                preview,
            },
            settings,
            ended: false,
        }
    }

    pub fn sink(&self) -> FrameSink {
        self.sink.clone()
    }

    pub fn settings(&self) -> ShareSettings {
        *self.settings.borrow()
    }

    /// Whether to stop capturing: the share stopped publishing or the capture ended.
    pub fn finished(&self) -> bool {
        self.ended || self.sink.events.is_closed()
    }

    /// `frame` was scaled for `resolution`.
    pub fn send(&self, resolution: Resolution, frame: CapturedFrame) {
        self.sink.send(resolution, frame);
    }

    /// The picker was cancelled or what was shared went away.
    pub fn end(&mut self) {
        if !std::mem::replace(&mut self.ended, true) {
            self.sink.events.send(CaptureEvent::Ended).ok();
        }
    }
}
