//! Hands captured frames to the share, with a video source made on the first
//! frame and again when the resolution setting changes.

use livekit::webrtc::prelude::{VideoBuffer, VideoFrame, VideoResolution, VideoRotation};
use livekit::webrtc::video_source::native::NativeVideoSource;
use tokio::sync::{mpsc, watch};

use super::CaptureEvent;
use super::preview_frames::PreviewTap;
use crate::voice::share_settings::{Resolution, ShareSettings};

pub struct Publisher {
    events: mpsc::UnboundedSender<CaptureEvent>,
    settings: watch::Receiver<ShareSettings>,
    preview: PreviewTap,
    source: Option<(Resolution, NativeVideoSource)>,
    ended: bool,
}

impl Publisher {
    pub fn new(
        events: mpsc::UnboundedSender<CaptureEvent>,
        settings: watch::Receiver<ShareSettings>,
        preview: PreviewTap,
    ) -> Self {
        Self {
            events,
            settings,
            preview,
            source: None,
            ended: false,
        }
    }

    pub fn settings(&self) -> ShareSettings {
        *self.settings.borrow()
    }

    pub fn watch_settings(&self) -> watch::Receiver<ShareSettings> {
        self.settings.clone()
    }

    /// Whether to stop capturing: the share stopped publishing, such as when
    /// the room refused it, or the capture ended.
    pub fn finished(&self) -> bool {
        self.ended || self.events.is_closed()
    }

    /// `buffer` was scaled for `resolution`.
    pub fn send(&mut self, resolution: Resolution, buffer: impl AsRef<dyn VideoBuffer>) {
        let source = match &self.source {
            Some((made_for, source)) if *made_for == resolution => source,
            _ => {
                let size = VideoResolution {
                    width: buffer.as_ref().width(),
                    height: buffer.as_ref().height(),
                };
                let source = NativeVideoSource::new(size, true);
                self.events
                    .send(CaptureEvent::Started(resolution, source.clone()))
                    .ok();
                &self.source.insert((resolution, source)).1
            }
        };
        self.preview.answer(buffer.as_ref());
        source.capture_frame(&VideoFrame::new(VideoRotation::VideoRotation0, buffer));
    }

    /// The picker was cancelled or what was shared went away.
    pub fn end(&mut self) {
        if !std::mem::replace(&mut self.ended, true) {
            self.events.send(CaptureEvent::Ended).ok();
        }
    }
}
