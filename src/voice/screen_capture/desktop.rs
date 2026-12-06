//! libwebrtc's capturer: the whole screen on X11, and on Wayland a portal
//! cast read back to system memory. Used where the GPU cannot convert frames
//! or the portal is missing.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use livekit::webrtc::desktop_capturer::{
    CaptureError, DesktopCaptureSourceType, DesktopCapturer, DesktopCapturerOptions, DesktopFrame,
};

use super::cpu::{CpuConverter, PixelFormat, RgbImage};
use super::publisher::Publisher;

/// Asks for frames at the chosen frame rate until stopped or the capture ends.
pub fn run(stop: &tokio::sync::watch::Receiver<bool>, mut publisher: Publisher) {
    let mut options = DesktopCapturerOptions::new(DesktopCaptureSourceType::Generic);
    options.set_include_cursor(true);
    let Some(mut capturer) = DesktopCapturer::new(options) else {
        eprintln!("voice: no screen capturer on this system");
        publisher.end();
        return;
    };
    let ended = Arc::new(AtomicBool::new(false));
    let mut sender = Sender {
        publisher,
        cpu: CpuConverter::default(),
        ended: ended.clone(),
    };
    let settings = sender.publisher.watch_settings();
    capturer.start_capture(None, move |result| sender.send(result));
    let mut next = Instant::now();
    while !*stop.borrow() && !ended.load(Ordering::Relaxed) {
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

struct Sender {
    publisher: Publisher,
    cpu: CpuConverter,
    ended: Arc<AtomicBool>,
}

impl Sender {
    fn send(&mut self, result: Result<DesktopFrame, CaptureError>) {
        if self.publisher.finished() {
            self.ended.store(true, Ordering::Relaxed);
            return;
        }
        let frame = match result {
            Ok(frame) => frame,
            // The portal is still asking, or the screen did not change.
            Err(CaptureError::Temporary) => return,
            Err(CaptureError::Permanent) => {
                self.publisher.end();
                self.ended.store(true, Ordering::Relaxed);
                return;
            }
        };
        let (Ok(width), Ok(height)) = (u32::try_from(frame.width()), u32::try_from(frame.height()))
        else {
            return;
        };
        let image = RgbImage {
            pixels: frame.data(),
            stride: frame.stride(),
            width,
            height,
            format: PixelFormat::Bgra,
        };
        let resolution = self.publisher.settings().resolution;
        if let Some(buffer) = self.cpu.convert(&image, resolution) {
            self.publisher.send(resolution, buffer);
        }
    }
}
