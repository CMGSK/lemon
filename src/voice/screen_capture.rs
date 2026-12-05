//! On Wayland the desktop portal asks which screen or window to share;
//! elsewhere it is the whole screen.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use livekit::webrtc::desktop_capturer::{
    CaptureError, DesktopCaptureSourceType, DesktopCapturer, DesktopCapturerOptions, DesktopFrame,
};
use livekit::webrtc::native::yuv_helper;
use livekit::webrtc::prelude::{
    I420Buffer, VideoBuffer as _, VideoFrame, VideoResolution, VideoRotation,
};
use livekit::webrtc::video_source::native::NativeVideoSource;
use tokio::sync::{mpsc, watch};

use super::share_settings::{Resolution, ShareSettings};
use crate::runtime::RUNTIME;

#[derive(Debug)]
pub enum CaptureEvent {
    /// The first frame arrived, or the first after the resolution changed, so
    /// there is a new source to publish.
    Started(NativeVideoSource),
    /// The picker was cancelled or the shared screen or window went away.
    Ended,
}

/// Dropping it stops capturing.
pub struct ScreenCapture {
    stop: Arc<AtomicBool>,
}

impl ScreenCapture {
    /// Captures at the frame rate and resolution `settings` holds, following
    /// them as they change.
    pub fn start(
        settings: watch::Receiver<ShareSettings>,
    ) -> (Self, mpsc::UnboundedReceiver<CaptureEvent>) {
        let stop = Arc::new(AtomicBool::new(false));
        let (events, received) = mpsc::unbounded_channel();
        let stopped = stop.clone();
        let spawned = std::thread::Builder::new()
            .name("screen-capture".into())
            .spawn({
                let events = events.clone();
                move || capture(&stopped, settings, events)
            });
        if let Err(error) = spawned {
            eprintln!("voice: could not capture the screen: {error}");
            events.send(CaptureEvent::Ended).ok();
        }
        (Self { stop }, received)
    }
}

impl Drop for ScreenCapture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Asks for frames at the chosen frame rate until stopped or the capture ends.
fn capture(
    stop: &AtomicBool,
    settings: watch::Receiver<ShareSettings>,
    events: mpsc::UnboundedSender<CaptureEvent>,
) {
    // The video source spawns its tasks on whichever runtime it is made in.
    let _runtime = RUNTIME.enter();
    let mut options = DesktopCapturerOptions::new(DesktopCaptureSourceType::Generic);
    options.set_include_cursor(true);
    let Some(mut capturer) = DesktopCapturer::new(options) else {
        eprintln!("voice: no screen capturer on this system");
        events.send(CaptureEvent::Ended).ok();
        return;
    };
    let ended = Arc::new(AtomicBool::new(false));
    let mut sender = Sender {
        events,
        settings: settings.clone(),
        source: None,
        ended: ended.clone(),
    };
    capturer.start_capture(None, move |result| sender.send(result));
    let mut next = Instant::now();
    while !stop.load(Ordering::Relaxed) && !ended.load(Ordering::Relaxed) {
        capturer.capture_frame();
        next += Duration::from_secs(1) / settings.borrow().frame_rate.fps();
        let now = Instant::now();
        match next.checked_duration_since(now) {
            Some(wait) => std::thread::sleep(wait),
            // Behind, so skip the missed frames instead of bursting.
            None => next = now,
        }
    }
}

/// Feeds captured frames to the video source, made on the first frame and
/// again when the resolution changes.
struct Sender {
    events: mpsc::UnboundedSender<CaptureEvent>,
    settings: watch::Receiver<ShareSettings>,
    source: Option<(Resolution, NativeVideoSource)>,
    ended: Arc<AtomicBool>,
}

impl Sender {
    fn send(&mut self, result: Result<DesktopFrame, CaptureError>) {
        // The share stopped publishing, such as when the room refused it.
        if self.events.is_closed() {
            self.ended.store(true, Ordering::Relaxed);
            return;
        }
        let frame = match result {
            Ok(frame) => frame,
            // The portal is still asking, or the screen did not change.
            Err(CaptureError::Temporary) => return,
            Err(CaptureError::Permanent) => {
                if !self.ended.swap(true, Ordering::Relaxed) {
                    self.events.send(CaptureEvent::Ended).ok();
                }
                return;
            }
        };
        let resolution = self.settings.borrow().resolution;
        let Some(buffer) = to_i420(&frame, resolution) else {
            return;
        };
        let source = match &self.source {
            Some((made_for, source)) if *made_for == resolution => source,
            _ => {
                let source = NativeVideoSource::new(
                    VideoResolution {
                        width: buffer.width(),
                        height: buffer.height(),
                    },
                    true,
                );
                self.events.send(CaptureEvent::Started(source.clone())).ok();
                &self.source.insert((resolution, source)).1
            }
        };
        source.capture_frame(&VideoFrame::new(VideoRotation::VideoRotation0, buffer));
    }
}

/// The capturer's BGRA, which libyuv calls ARGB, as I420 scaled to fit.
fn to_i420(frame: &DesktopFrame, resolution: Resolution) -> Option<I420Buffer> {
    let (width, height) = (
        u32::try_from(frame.width()).ok()?,
        u32::try_from(frame.height()).ok()?,
    );
    if width == 0 || height == 0 {
        return None;
    }
    let mut buffer = I420Buffer::new(width, height);
    let (stride_y, stride_u, stride_v) = buffer.strides();
    let (y, u, v) = buffer.data_mut();
    yuv_helper::argb_to_i420(
        frame.data(),
        frame.stride(),
        y,
        stride_y,
        u,
        stride_u,
        v,
        stride_v,
        frame.width(),
        frame.height(),
    );
    let (fit_width, fit_height) = resolution.fit(width, height);
    Some(if (fit_width, fit_height) == (width, height) {
        buffer
    } else {
        buffer.scale(fit_width as i32, fit_height as i32)
    })
}
