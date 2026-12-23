#[cfg(target_os = "linux")]
mod cast;
#[cfg(target_os = "linux")]
mod compositor;
mod cpu;
mod desktop;
#[cfg(target_os = "linux")]
mod formats;
#[cfg(target_os = "linux")]
mod fourcc;
mod frame_buffers;
#[cfg(target_os = "linux")]
mod frame_gate;
#[cfg(target_os = "linux")]
mod gpu;
#[cfg(target_os = "linux")]
mod ipc;
#[cfg(target_os = "linux")]
mod niri;
#[cfg(target_os = "linux")]
mod owners;
#[cfg(target_os = "linux")]
mod portal;
mod preview_frames;
mod publisher;
mod snapshot;
#[cfg(target_os = "linux")]
mod stream;
mod target;
#[cfg(target_os = "linux")]
mod turn;
#[cfg(target_os = "linux")]
mod wayland;

#[cfg(target_os = "linux")]
use anyhow::Context as _;
use tokio::sync::{mpsc, watch};

#[cfg(target_os = "linux")]
use compositor::Compositor;
pub use cpu::{CapturedFrame, FrameData};
#[cfg(test)]
pub(crate) use cpu::{CpuConverter, PixelFormat, RgbImage};
#[cfg(target_os = "linux")]
pub use owners::{WindowApp, window_app};
pub use publisher::LocalVideoSource;
pub use snapshot::snapshot;
pub use target::{CaptureSource, CaptureSources, CaptureTarget};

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
    target: &CaptureTarget,
    runtime: &tokio::runtime::Handle,
    mut stopped: watch::Receiver<bool>,
    events: pipewire::channel::Sender<stream::Control>,
) -> anyhow::Result<Option<cast::Cast>> {
    let ended = move || {
        events.send(stream::Control::Ended).ok();
    };
    runtime.block_on(async {
        tokio::select! {
            biased;
            _ = stopped.changed() => Ok(None),
            cast = async {
                match target {
                    CaptureTarget::Ask => Ok(portal::ask(ended).await?),
                    target => niri::open(target, ended).await.map(Some),
                }
            } => cast,
        }
    })
}

pub fn can_list_sources() -> bool {
    #[cfg(target_os = "linux")]
    return Compositor::current().is_some();
    #[cfg(not(target_os = "linux"))]
    false
}

pub async fn end_casts() {
    #[cfg(target_os = "linux")]
    niri::end_all().await;
}

pub fn sources() -> anyhow::Result<CaptureSources> {
    #[cfg(target_os = "linux")]
    return Compositor::current()
        .context("this desktop doesn't list its windows")?
        .sources();
    #[cfg(not(target_os = "linux"))]
    anyhow::bail!("this desktop doesn't list its windows")
}

impl ScreenCapture {
    pub fn start(
        settings: watch::Receiver<ShareSettings>,
        target: CaptureTarget,
    ) -> (Self, mpsc::UnboundedReceiver<CaptureEvent>) {
        let (events, received) = mpsc::unbounded_channel();
        let (stop, stopped) = watch::channel(false);
        #[cfg(target_os = "linux")]
        let (control, commands) = pipewire::channel::channel();
        #[cfg(target_os = "linux")]
        let sender = control.clone();
        let (preview, tap) = preview_frames::channel();
        #[cfg(target_os = "linux")]
        let runtime = tokio::runtime::Handle::current();
        #[cfg(target_os = "linux")]
        runtime.spawn(stream::follow_settings(settings.clone(), control.clone()));
        let publisher = Publisher::new(events.clone(), settings, tap);
        let spawned = std::thread::Builder::new()
            .name("screen-capture".into())
            .spawn(move || {
                #[cfg(target_os = "linux")]
                {
                    if target != CaptureTarget::Ask
                        && Compositor::current() == Some(Compositor::Standard)
                    {
                        let capture = wayland::run(&target, stopped, publisher);
                        if let Err(error) = runtime.block_on(capture) {
                            eprintln!("voice: could not capture the screen ({error:#})");
                        }
                        return;
                    }
                    pipewire::init();
                    match open_cast(&target, &runtime, stopped.clone(), sender.clone()) {
                        Ok(Some(cast)) => {
                            let _session = cast.session;
                            stream::run(cast.remote, cast.node, sender, commands, publisher);
                            return;
                        }
                        Ok(None) => return,
                        Err(error) => {
                            eprintln!("voice: could not start the screen cast ({error:#})");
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
