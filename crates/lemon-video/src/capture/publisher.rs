use std::sync::{Arc, Mutex};

use tokio::sync::{mpsc, watch};

use super::CaptureEvent;
use super::cpu::CapturedFrame;
use super::preview_frames::PreviewTap;
use crate::frame::VideoResolution;
use crate::settings::{Resolution, ShareSettings};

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

#[derive(Clone)]
pub struct FrameSink {
    events: mpsc::UnboundedSender<CaptureEvent>,
    source: Arc<Mutex<Option<(Resolution, LocalVideoSource)>>>,
    preview: PreviewTap,
}

impl FrameSink {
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

    pub fn settings(&self) -> ShareSettings {
        *self.settings.borrow()
    }

    pub async fn settings_changed(&mut self) -> bool {
        self.settings.changed().await.is_ok()
    }

    pub fn finished(&self) -> bool {
        self.ended || self.sink.events.is_closed()
    }

    pub fn send(&self, resolution: Resolution, frame: CapturedFrame) {
        self.sink.send(resolution, frame);
    }

    pub fn end(&mut self) {
        if !std::mem::replace(&mut self.ended, true) {
            self.sink.events.send(CaptureEvent::Ended).ok();
        }
    }
}
