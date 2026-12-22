use anyhow::Context as _;
use wayland_client::backend::ReadEventsGuard;
use wayland_client::backend::WaylandError;
use wayland_client::protocol::wl_buffer::WlBuffer;
use wayland_client::protocol::wl_output;
use wayland_client::protocol::wl_shm::WlShm;
use wayland_client::protocol::wl_shm_pool::WlShmPool;
use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle, WEnum, delegate_noop};
use wayland_protocols::ext::image_capture_source::v1::client::{
    ext_foreign_toplevel_image_capture_source_manager_v1::ExtForeignToplevelImageCaptureSourceManagerV1,
    ext_image_capture_source_v1::ExtImageCaptureSourceV1,
    ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1,
};
use wayland_protocols::ext::image_copy_capture::v1::client::{
    ext_image_copy_capture_frame_v1::{self, ExtImageCopyCaptureFrameV1, FailureReason},
    ext_image_copy_capture_manager_v1::{ExtImageCopyCaptureManagerV1, Options},
    ext_image_copy_capture_session_v1::{self, ExtImageCopyCaptureSessionV1},
};
use wayland_protocols::wp::linux_dmabuf::zv1::client::{
    zwp_linux_buffer_params_v1::ZwpLinuxBufferParamsV1, zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1,
};

use super::buffer::Buffer;
use super::catalog::Catalog;
use super::constraints::Constraints;
use crate::capture::cpu::PixelFormat;
use crate::capture::target::CaptureTarget;
use crate::capture::turn::Turn;

pub enum Outcome {
    Waiting,
    Ready,
    Failed,
    Ended,
}

pub struct Session {
    queue: EventQueue<Capturing>,
    state: Capturing,
    capture: ExtImageCopyCaptureSessionV1,
    shm: WlShm,
    dmabuf: Option<ZwpLinuxDmabufV1>,
    buffer: Option<Buffer>,
    picture: Option<Turn>,
}

#[derive(Default)]
pub struct Capturing {
    offered: Constraints,
    constraints: Option<Constraints>,
    frame: Option<ExtImageCopyCaptureFrameV1>,
    turn: Turn,
    answer: Option<Answer>,
    ended: bool,
}

enum Answer {
    Ready,
    Failed,
    Refit,
}

impl Session {
    pub fn open(connection: &Connection, target: &CaptureTarget) -> anyhow::Result<Self> {
        let mut catalog = Catalog::open(connection)?;
        catalog.read()?;
        let queue = connection.new_event_queue::<Capturing>();
        let handle = queue.handle();
        let globals = &catalog.globals;
        let source = match target {
            CaptureTarget::Window(id) => {
                let window = catalog
                    .windows()
                    .find(|window| window.id == *id)
                    .context("the window is gone")?;
                let sources: ExtForeignToplevelImageCaptureSourceManagerV1 =
                    globals.bind(&handle, 1..=1, ())?;
                sources.create_source(&window.handle, &handle, ())
            }
            CaptureTarget::Screen(name) => {
                let screens = catalog.screens();
                let screen = screens
                    .iter()
                    .find(|screen| screen.name == *name)
                    .context("the screen is gone")?;
                let sources: ExtOutputImageCaptureSourceManagerV1 =
                    globals.bind(&handle, 1..=1, ())?;
                sources.create_source(&screen.output, &handle, ())
            }
            CaptureTarget::Ask => anyhow::bail!("nothing was picked"),
        };
        let captures: ExtImageCopyCaptureManagerV1 = globals.bind(&handle, 1..=1, ())?;
        let capture = captures.create_session(&source, Options::PaintCursors, &handle, ());
        source.destroy();
        Ok(Self {
            state: Capturing::default(),
            capture,
            shm: globals.bind(&handle, 1..=1, ())?,
            dmabuf: globals.bind(&handle, 3..=3, ()).ok(),
            buffer: None,
            picture: None,
            queue,
        })
    }

    pub fn advance(&mut self) -> anyhow::Result<Outcome> {
        self.queue.dispatch_pending(&mut self.state)?;
        if self.state.ended {
            return Ok(Outcome::Ended);
        }
        Ok(match self.state.answer.take() {
            None => Outcome::Waiting,
            Some(Answer::Ready) => {
                self.picture = Some(self.state.turn);
                Outcome::Ready
            }
            Some(Answer::Failed) => Outcome::Failed,
            Some(Answer::Refit) => {
                (self.buffer, self.picture) = (None, None);
                Outcome::Waiting
            }
        })
    }

    pub fn can_ask(&self) -> bool {
        self.state.constraints.is_some() && self.state.frame.is_none()
    }

    pub fn ask(&mut self, layouts: &[(PixelFormat, Vec<u64>)]) -> anyhow::Result<()> {
        let Some(constraints) = &self.state.constraints else {
            return Ok(());
        };
        if self
            .buffer
            .as_ref()
            .is_none_or(|buffer| !buffer.fits(constraints))
        {
            self.picture = None;
            self.buffer = Some(self.allocate(constraints, layouts)?);
        }
        let Some(buffer) = &self.buffer else {
            return Ok(());
        };
        let frame = self.capture.create_frame(&self.queue.handle(), ());
        frame.attach_buffer(&buffer.wayland);
        frame.damage_buffer(0, 0, buffer.width as i32, buffer.height as i32);
        frame.capture();
        self.state.turn = Turn::Normal;
        self.state.frame = Some(frame);
        Ok(())
    }

    fn allocate(
        &self,
        constraints: &Constraints,
        layouts: &[(PixelFormat, Vec<u64>)],
    ) -> anyhow::Result<Buffer> {
        let queue = self.queue.handle();
        if let Some(dmabuf) = &self.dmabuf
            && !layouts.is_empty()
        {
            match Buffer::on_gpu(dmabuf, constraints, layouts, &queue) {
                Ok(buffer) => return Ok(buffer),
                Err(error) => {
                    eprintln!("voice: capturing through shared memory: {error:#}");
                }
            }
        }
        Buffer::in_memory(&self.shm, constraints, &queue)
    }

    pub fn picture(&self) -> Option<(&Buffer, Turn)> {
        self.buffer.as_ref().zip(self.picture)
    }

    pub fn prepare_read(&self) -> anyhow::Result<Option<ReadEventsGuard>> {
        match self.queue.flush() {
            Err(WaylandError::Io(error)) if error.kind() != std::io::ErrorKind::WouldBlock => {
                Err(error).context("lost the connection to the desktop")
            }
            _ => Ok(self.queue.prepare_read()),
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(frame) = self.state.frame.take() {
            frame.destroy();
        }
        self.capture.destroy();
        self.queue.flush().ok();
    }
}

impl Dispatch<ExtImageCopyCaptureSessionV1, ()> for Capturing {
    fn event(
        state: &mut Self,
        _: &ExtImageCopyCaptureSessionV1,
        event: ext_image_copy_capture_session_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use ext_image_copy_capture_session_v1::Event;
        match event {
            Event::BufferSize { width, height } => {
                (state.offered.width, state.offered.height) = (width, height);
            }
            Event::ShmFormat { format } => state.offered.offer_memory(format.into()),
            Event::DmabufDevice { device } => {
                state.offered.device = device.try_into().ok().map(u64::from_ne_bytes);
            }
            Event::DmabufFormat { format, modifiers } => {
                state.offered.offer_gpu(format, &modifiers);
            }
            Event::Done => state.constraints = Some(std::mem::take(&mut state.offered)),
            Event::Stopped => state.ended = true,
            _ => {}
        }
    }
}

impl Dispatch<ExtImageCopyCaptureFrameV1, ()> for Capturing {
    fn event(
        state: &mut Self,
        frame: &ExtImageCopyCaptureFrameV1,
        event: ext_image_copy_capture_frame_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use ext_image_copy_capture_frame_v1::Event;
        let answer = match event {
            Event::Transform { transform } => {
                state.turn = turn(transform);
                return;
            }
            Event::Ready => Answer::Ready,
            Event::Failed { reason } => match reason {
                WEnum::Value(FailureReason::BufferConstraints) => Answer::Refit,
                WEnum::Value(FailureReason::Stopped) => {
                    state.ended = true;
                    Answer::Failed
                }
                _ => Answer::Failed,
            },
            _ => return,
        };
        frame.destroy();
        state.frame = None;
        state.answer = Some(answer);
    }
}

fn turn(transform: WEnum<wl_output::Transform>) -> Turn {
    use wl_output::Transform;
    match transform {
        WEnum::Value(Transform::_90) => Turn::Quarter,
        WEnum::Value(Transform::_180) => Turn::Half,
        WEnum::Value(Transform::_270) => Turn::ThreeQuarters,
        WEnum::Value(Transform::Flipped) => Turn::Flipped,
        WEnum::Value(Transform::Flipped90) => Turn::FlippedQuarter,
        WEnum::Value(Transform::Flipped180) => Turn::FlippedHalf,
        WEnum::Value(Transform::Flipped270) => Turn::FlippedThreeQuarters,
        _ => Turn::Normal,
    }
}

delegate_noop!(Capturing: ignore WlShm);
delegate_noop!(Capturing: ignore WlShmPool);
delegate_noop!(Capturing: ignore WlBuffer);
delegate_noop!(Capturing: ignore ZwpLinuxDmabufV1);
delegate_noop!(Capturing: ignore ZwpLinuxBufferParamsV1);
delegate_noop!(Capturing: ignore ExtImageCaptureSourceV1);
delegate_noop!(Capturing: ignore ExtImageCopyCaptureManagerV1);
delegate_noop!(Capturing: ignore ExtOutputImageCaptureSourceManagerV1);
delegate_noop!(Capturing: ignore ExtForeignToplevelImageCaptureSourceManagerV1);
