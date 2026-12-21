//! Capture for the local screen share. Wayland offers compositor buffers
//! through the desktop portal and PipeWire.

mod cpu;
mod desktop;
#[cfg(target_os = "linux")]
mod formats;
mod frame_buffers;
#[cfg(target_os = "linux")]
mod gpu;
#[cfg(target_os = "linux")]
mod portal;
mod preview_frames;
mod publisher;
#[cfg(target_os = "linux")]
mod stream;

use tokio::sync::{mpsc, watch};

pub use cpu::{CapturedFrame, FrameData};
#[cfg(test)]
pub(crate) use cpu::{CpuConverter, PixelFormat, RgbImage};
#[cfg(all(test, target_os = "linux"))]
pub(crate) use gpu::debug_probe as gpu_debug_probe;
pub use publisher::LocalVideoSource;

use crate::settings::{Resolution, ShareSettings};
use publisher::Publisher;

pub use preview_frames::{PreviewFrame, PreviewFrames};

#[derive(Debug)]
pub enum CaptureEvent {
    Started(Resolution, LocalVideoSource),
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
    runtime: &tokio::runtime::Handle,
    mut stopped: watch::Receiver<bool>,
    events: pipewire::channel::Sender<stream::Control>,
) -> ashpd::Result<Option<portal::Cast>> {
    runtime.block_on(async {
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
        let publisher = Publisher::new(events.clone(), settings, tap);
        #[cfg(target_os = "linux")]
        let runtime = tokio::runtime::Handle::current();
        let spawned = std::thread::Builder::new()
            .name("screen-capture".into())
            .spawn(move || {
                #[cfg(target_os = "linux")]
                {
                    pipewire::init();
                    match open_cast(&runtime, stopped.clone(), sender.clone()) {
                        Ok(Some(cast)) => {
                            stream::run(cast.remote, cast.node, sender, commands, publisher);
                            return;
                        }
                        Ok(None) => return,
                        Err(error) => {
                            eprintln!("voice: portal unavailable ({error})");
                        }
                    }
                }
                desktop::run(stopped, publisher);
            });
        if let Err(error) = spawned {
            eprintln!("voice: could not start screen capture: {error}");
            let _ = events.send(CaptureEvent::Ended);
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
        let _ = self.stop.send(true);
        #[cfg(target_os = "linux")]
        let _ = self.control.send(stream::Control::Stop);
    }
}
