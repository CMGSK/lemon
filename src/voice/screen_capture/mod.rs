//! Capture for the local screen share. Wayland offers compositor buffers
//! through the desktop portal. Other desktops use WebRTC's capturer.

mod cpu;
mod desktop;
#[cfg(target_os = "linux")]
mod formats;
#[cfg(target_os = "linux")]
mod gpu;
#[cfg(target_os = "linux")]
mod portal;
mod preview_frames;
mod publisher;
#[cfg(target_os = "linux")]
mod stream;

use livekit::webrtc::video_source::native::NativeVideoSource;
use tokio::sync::{mpsc, watch};

use crate::runtime::RUNTIME;
use crate::voice::share_settings::{Resolution, ShareSettings};
use publisher::Publisher;

pub use preview_frames::PreviewFrames;

#[derive(Debug)]
pub enum CaptureEvent {
    Started(Resolution, NativeVideoSource),
    Ended,
}

pub struct ScreenCapture {
    preview: PreviewFrames,
    stop: watch::Sender<bool>,
    #[cfg(target_os = "linux")]
    control: pipewire::channel::Sender<stream::Control>,
}

#[cfg(target_os = "linux")]
fn open_cast(
    mut stopped: watch::Receiver<bool>,
    events: pipewire::channel::Sender<stream::Control>,
) -> ashpd::Result<Option<portal::Cast>> {
    RUNTIME.block_on(async {
        tokio::select! {
            biased;
            _ = stopped.changed() => Ok(None),
            cast = portal::ask(move || { events.send(stream::Control::Ended).ok(); }) => cast,
        }
    })
}

impl ScreenCapture {
    pub fn start(
        settings: watch::Receiver<ShareSettings>,
    ) -> (Self, mpsc::UnboundedReceiver<CaptureEvent>) {
        let (events, received) = mpsc::unbounded_channel();
        let (stop, stopped) = watch::channel(false);
        #[cfg(target_os = "linux")]
        let (control, commands) = pipewire::channel::channel();
        #[cfg(target_os = "linux")]
        let sender = control.clone();
        let (preview, tap) = preview_frames::channel();
        let mut publisher = Publisher::new(events.clone(), settings, tap);
        let spawned = std::thread::Builder::new()
            .name("screen-capture".into())
            .spawn(move || {
                let _runtime = RUNTIME.enter();
                #[cfg(target_os = "linux")]
                if std::env::var_os("WAYLAND_DISPLAY").is_some()
                    && gpu::available()
                    && crate::voice::webrtc_pipewire::load().is_ok()
                {
                    pipewire::init();
                    match open_cast(stopped.clone(), sender.clone()) {
                        Ok(Some(cast)) => {
                            stream::run(cast.remote, cast.node, sender, commands, publisher);
                            return;
                        }
                        Ok(None) => return publisher.end(),
                        Err(error) => eprintln!("voice: desktop portal unavailable: {error}"),
                    }
                }
                if !*stopped.borrow() {
                    desktop::run(&stopped, publisher);
                }
            });
        if let Err(error) = spawned {
            eprintln!("voice: could not start screen capture: {error}");
            events.send(CaptureEvent::Ended).ok();
        }
        (
            Self {
                preview,
                stop,
                #[cfg(target_os = "linux")]
                control,
            },
            received,
        )
    }

    pub fn preview_frames(&self) -> PreviewFrames {
        self.preview.clone()
    }
}

impl Drop for ScreenCapture {
    fn drop(&mut self) {
        self.stop.send_replace(true);
        #[cfg(target_os = "linux")]
        self.control.send(stream::Control::Stop).ok();
    }
}
