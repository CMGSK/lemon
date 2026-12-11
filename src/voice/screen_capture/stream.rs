//! Reads the portal's cast from PipeWire: DMA-BUFs converted on the GPU when
//! it can, shared memory converted on the CPU otherwise.

use std::cell::RefCell;
use std::rc::Rc;

use pipewire as pw;
use pw::properties::properties;
use pw::spa;
use pw::stream::{Stream, StreamFlags, StreamRc, StreamState};
use spa::buffer::meta::{MetaHeader, MetaHeaderFlags, MetaVideoCrop};
use spa::buffer::{ChunkFlags, DataType};
use spa::param::ParamType;
use spa::pod::Pod;

use super::cpu::{CpuConverter, PixelFormat, RgbImage};
use super::formats::{self, Format};
use super::gpu::{DmaBufImage, GpuConverter, Region};
use super::publisher::Publisher;
use std::os::fd::OwnedFd;

/// What the capture thread is told from outside the PipeWire loop.
pub enum Control {
    /// The share no longer wants frames.
    Stop,
    /// The cast was ended from outside, such as from the compositor.
    Ended,
    /// Negotiate again, for a new frame rate or after the GPU gave up.
    Reconnect,
}

/// Captures until stopped or the cast ends.
pub fn run(
    remote: OwnedFd,
    node: u32,
    sender: pw::channel::Sender<Control>,
    control: pw::channel::Receiver<Control>,
    publisher: Publisher,
) {
    let fps = publisher.settings().frame_rate.fps();
    let sink = publisher.sink();
    let state = Rc::new(RefCell::new(State {
        publisher,
        gpu: GpuConverter::new(move |resolution, frame| sink.send(resolution, frame)),
        cpu: CpuConverter::default(),
        format: None,
        fps,
        reconnecting: false,
    }));
    let capture = match Capture::open(remote, node, &state, sender) {
        Ok(capture) => capture,
        Err(error) => {
            eprintln!("voice: could not read the screen cast: {error}");
            state.borrow_mut().publisher.end();
            return;
        }
    };
    let _control = control.attach(capture.mainloop.loop_(), {
        let (mainloop, stream) = (capture.mainloop.clone(), capture.stream.clone());
        let (node, state) = (capture.node, state.clone());
        move |message| match message {
            Control::Stop => mainloop.quit(),
            Control::Ended => {
                state.borrow_mut().publisher.end();
                mainloop.quit();
            }
            Control::Reconnect => {
                if let Err(error) = reconnect(&stream, node, &state) {
                    eprintln!("voice: could not read the screen cast: {error}");
                    state.borrow_mut().publisher.end();
                    mainloop.quit();
                }
            }
        }
    });
    capture.mainloop.run();
}

/// What the stream's callbacks share.
struct State {
    publisher: Publisher,
    /// `None` when the GPU cannot convert frames, so only shared memory is
    /// asked for.
    gpu: Option<GpuConverter>,
    cpu: CpuConverter,
    format: Option<Format>,
    /// The frame rate the stream was connected with.
    fps: u32,
    /// Set while the stream disconnects to connect again, which is not the
    /// cast ending.
    reconnecting: bool,
}

/// Everything PipeWire needs kept alive while capturing. Fields drop in
/// order, and a listener must go before the object it listens to.
struct Capture {
    _listener: pw::stream::StreamListener<()>,
    stream: StreamRc,
    _core: pw::core::CoreRc,
    _context: pw::context::ContextRc,
    mainloop: pw::main_loop::MainLoopRc,
    node: u32,
}

impl Capture {
    fn open(
        remote: OwnedFd,
        node: u32,
        state: &Rc<RefCell<State>>,
        control: pw::channel::Sender<Control>,
    ) -> Result<Self, pw::Error> {
        let mainloop = pw::main_loop::MainLoopRc::new(None)?;
        let context = pw::context::ContextRc::new(&mainloop, None)?;
        let core = context.connect_fd_rc(remote, None)?;
        let stream = StreamRc::new(
            core.clone(),
            "lemon-screen-capture",
            properties! {
                *pw::keys::MEDIA_TYPE => "Video",
                *pw::keys::MEDIA_CATEGORY => "Capture",
                *pw::keys::MEDIA_ROLE => "Screen",
            },
        )?;
        let listener = stream
            .add_local_listener::<()>()
            .state_changed({
                let (state, mainloop) = (state.clone(), mainloop.clone());
                let retry = control.clone();
                move |_, _, _, new| {
                    let mut state = state.borrow_mut();
                    match new {
                        StreamState::Error(error) if state.gpu.take().is_some() => {
                            eprintln!("voice: GPU cast negotiation failed ({error}); retrying in shared memory");
                            state.reconnecting = true;
                            // Reconnect may synchronously enter this callback while
                            // PipeWire holds the control channel mutex.
                            let retry = retry.clone();
                            crate::runtime::RUNTIME.spawn_blocking(move || retry.send(Control::Reconnect).ok());
                            return;
                        }
                        StreamState::Error(error) => {
                            eprintln!(
                                "voice: the screen cast failed: {error} (gpu={}, fps={})",
                                state.gpu.is_some(),
                                state.fps
                            );
                        }
                        StreamState::Unconnected if !state.reconnecting => {}
                        StreamState::Unconnected => return,
                        _ => {
                            state.reconnecting = false;
                            return;
                        }
                    }
                    state.publisher.end();
                    mainloop.quit();
                }
            })
            .param_changed({
                let state = state.clone();
                move |stream, _, id, pod| {
                    if id != ParamType::Format.as_raw() {
                        return;
                    }
                    let Some(format) = pod.and_then(formats::parse) else {
                        return;
                    };
                    state.borrow_mut().format = Some(format);
                    let Some(buffers) = formats::buffers(&format) else {
                        return;
                    };
                    if let Some(pod) = Pod::from_bytes(&buffers)
                        && let Err(error) = stream.update_params(&mut [pod])
                    {
                        eprintln!("voice: could not set up the screen cast's buffers: {error}");
                    }
                }
            })
            .process({
                let (state, mainloop) = (state.clone(), mainloop.clone());
                move |stream, _| {
                    let mut state = state.borrow_mut();
                    if state.publisher.finished() {
                        mainloop.quit();
                        return;
                    }
                    if state.process(stream) == Next::Reconnect && !state.reconnecting {
                        state.reconnecting = true;
                        control.send(Control::Reconnect).ok();
                    }
                }
            })
            .register()?;
        // Connecting runs the state callback, so the state must not stay
        // borrowed.
        let (fps, dmabuf) = {
            let state = state.borrow();
            (state.fps, state.dmabuf_layouts())
        };
        connect(&stream, node, fps, &dmabuf)?;
        Ok(Self {
            _listener: listener,
            stream,
            _core: core,
            _context: context,
            mainloop,
            node,
        })
    }
}

#[derive(PartialEq, Eq)]
enum Next {
    Continue,
    Reconnect,
}

impl State {
    /// What DMA-BUFs to ask for: none once the GPU gave up.
    fn dmabuf_layouts(&self) -> Vec<(PixelFormat, Vec<u64>)> {
        self.gpu
            .as_ref()
            .map(|gpu| gpu.layouts().to_vec())
            .unwrap_or_default()
    }

    /// Sends the newest frame and drops the older ones, which go back to
    /// the compositor.
    fn process(&mut self, stream: &Stream) -> Next {
        let mut newest = None;
        while let Some(buffer) = stream.dequeue_buffer() {
            newest = Some(buffer);
        }
        if let (Some(mut buffer), Some(format)) = (newest, self.format)
            && let Some(next) = self.send(&mut buffer, format)
        {
            return next;
        }
        if self.publisher.settings().frame_rate.fps() != self.fps {
            Next::Reconnect
        } else {
            Next::Continue
        }
    }

    /// `None` when the buffer holds no usable frame.
    fn send(&mut self, buffer: &mut pw::buffer::Buffer<'_>, format: Format) -> Option<Next> {
        if buffer.find_meta::<MetaHeader>().is_some_and(|header| {
            header
                .flags()
                .intersects(MetaHeaderFlags::CORRUPTED | MetaHeaderFlags::GAP)
        }) {
            return None;
        }
        let crop = buffer
            .find_meta::<MetaVideoCrop>()
            .map(|meta| meta.meta_region())
            .filter(|region| region.is_valid());
        let (x, y, width, height) = match crop {
            Some(region) => {
                let x = u32::try_from(region.position().x).ok()?;
                let y = u32::try_from(region.position().y).ok()?;
                let size = region.size();
                if x.checked_add(size.width)? > format.width
                    || y.checked_add(size.height)? > format.height
                {
                    return None;
                }
                (x, y, size.width, size.height)
            }
            None => (0, 0, format.width, format.height),
        };
        let data = buffer.datas_mut().first_mut()?;
        let chunk = data.chunk();
        let (offset, size) = (chunk.offset(), chunk.size());
        let stride = u32::try_from(chunk.stride()).ok()?;
        let crop_offset = y.checked_mul(stride)?.checked_add(x.checked_mul(4)?)?;
        if stride / 4 < format.width
            || chunk.flags().contains(ChunkFlags::CORRUPTED)
            || chunk.as_raw().flags & spa::sys::SPA_CHUNK_FLAG_EMPTY as i32 != 0
        {
            return None;
        }
        let settings = self.publisher.settings();
        let resolution = settings.resolution;
        if data.type_() == DataType::DmaBuf {
            let gpu = self.gpu.as_mut()?;
            let image = DmaBufImage {
                fd: data.fd(),
                offset: data.as_raw().mapoffset.checked_add(offset)?,
                stride,
                width: format.width,
                height: format.height,
                visible: Region {
                    x,
                    y,
                    width,
                    height,
                },
                format: format.pixels,
                modifier: format.modifier?,
            };
            let want_gpu = crate::voice::video::will_encode_on_gpu(settings.encoder);
            if !gpu.push(&image, resolution, want_gpu) {
                eprintln!("voice: the GPU could not convert the screen; using the CPU");
                self.gpu = None;
                return Some(Next::Reconnect);
            }
        } else {
            let start = usize::try_from(offset).ok()?;
            let end = start.checked_add(usize::try_from(size).ok()?)?;
            let image = RgbImage {
                pixels: data
                    .data()?
                    .get(start.checked_add(crop_offset as usize)?..end)?,
                stride,
                width,
                height,
                format: format.pixels,
            };
            let buffer = self.cpu.convert(&image, resolution)?;
            self.publisher.send(resolution, buffer);
        }
        None
    }
}

/// Connects again with the current frame rate, and without DMA-BUFs once
/// the GPU gave up.
fn reconnect(stream: &Stream, node: u32, state: &RefCell<State>) -> Result<(), pw::Error> {
    let (fps, dmabuf) = {
        let mut state = state.borrow_mut();
        state.reconnecting = true;
        state.format = None;
        state.fps = state.publisher.settings().frame_rate.fps();
        (state.fps, state.dmabuf_layouts())
    };
    // Both run the state callback, so the state must not be borrowed here.
    stream.disconnect()?;
    connect(stream, node, fps, &dmabuf)
}

fn connect(
    stream: &Stream,
    node: u32,
    fps: u32,
    dmabuf: &[(PixelFormat, Vec<u64>)],
) -> Result<(), pw::Error> {
    let offers = formats::offers(fps, dmabuf).ok_or(pw::Error::CreationFailed)?;
    let mut params = offers
        .iter()
        .map(|offer| Pod::from_bytes(offer).ok_or(pw::Error::CreationFailed))
        .collect::<Result<Vec<_>, _>>()?;
    stream.connect(
        spa::utils::Direction::Input,
        Some(node),
        StreamFlags::AUTOCONNECT | StreamFlags::MAP_BUFFERS,
        &mut params,
    )
}
