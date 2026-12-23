use std::cell::RefCell;
use std::os::fd::{AsRawFd, BorrowedFd, OwnedFd};
use std::rc::Rc;
use std::time::{Duration, Instant};

use pipewire as pw;
use pw::properties::properties;
use pw::spa;
use pw::stream::{Stream, StreamFlags, StreamRc, StreamState};
use spa::buffer::meta::{MetaHeader, MetaHeaderFlags, MetaVideoCrop};
use spa::buffer::{ChunkFlags, DataType};
use spa::param::ParamType;
use spa::pod::Pod;
use tokio::sync::watch;

use super::cpu::{CpuConverter, PixelFormat, RgbImage};
use super::formats::{self, Format};
use super::gpu::{DmaBufImage, GpuConverter, Region};
use super::publisher::Publisher;
use crate::settings::{Resolution, ShareSettings};

pub enum Control {
    Stop,
    Ended,
    Reconnect,
    SettingsChanged,
}

// A still window sends nothing by itself, so new settings can't wait for its next frame.
pub async fn follow_settings(
    mut settings: watch::Receiver<ShareSettings>,
    control: pw::channel::Sender<Control>,
) {
    while settings.changed().await.is_ok() {
        if control.send(Control::SettingsChanged).is_err() {
            return;
        }
    }
}

pub fn run(
    remote: OwnedFd,
    node: u32,
    sender: pw::channel::Sender<Control>,
    control: pw::channel::Receiver<Control>,
    publisher: Publisher,
) {
    let settings = publisher.settings();
    let state = Rc::new(RefCell::new(State {
        publisher,
        gpu: GpuConverter::new(),
        cpu: CpuConverter::default(),
        format: None,
        fps: settings.frame_rate.fps(),
        resolution: settings.resolution,
        gate: FrameGate::default(),
        last: None,
        mapped_buffers: false,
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
        let (node, state) = (capture.node, state);
        move |message| {
            match message {
                Control::Stop => return mainloop.quit(),
                Control::Ended => {
                    state.borrow_mut().publisher.end();
                    return mainloop.quit();
                }
                Control::Reconnect => {}
                Control::SettingsChanged => {
                    if state.borrow_mut().apply_settings() == Next::Continue {
                        return;
                    }
                }
            }
            if let Err(error) = reconnect(&stream, node, &state) {
                eprintln!("voice: could not read the screen cast: {error}");
                state.borrow_mut().publisher.end();
                mainloop.quit();
            }
        }
    });
    capture.mainloop.run();
}

struct State {
    publisher: Publisher,
    gpu: Option<GpuConverter>,
    cpu: CpuConverter,
    format: Option<Format>,
    fps: u32,
    resolution: Resolution,
    gate: FrameGate,
    last: Option<LastPicture>,
    mapped_buffers: bool,
    reconnecting: bool,
}

#[derive(Debug, Default)]
pub(crate) struct FrameGate {
    next_due: Option<Instant>,
}

impl FrameGate {
    #[inline]
    fn period(fps: u32) -> Duration {
        Duration::from_secs_f64(1.0 / f64::from(fps.max(1)))
    }

    #[inline]
    fn margin(period: Duration) -> Duration {
        (period / 10).min(Duration::from_millis(2))
    }

    #[inline]
    pub(crate) fn is_due(&self, now: Instant, fps: u32) -> bool {
        let Some(due) = self.next_due else {
            return true;
        };
        let margin = Self::margin(Self::period(fps));
        now >= due.checked_sub(margin).unwrap_or(due)
    }

    #[inline]
    pub(crate) fn record(&mut self, now: Instant, fps: u32) {
        let period = Self::period(fps);
        let margin = Self::margin(period);
        self.next_due = Some(match self.next_due {
            None => now + period,
            Some(due) => {
                let advanced = due + period;
                if advanced < now + margin {
                    now + period
                } else {
                    advanced
                }
            }
        });
    }

    #[cfg(test)]
    pub(crate) fn allow(&mut self, now: Instant, fps: u32) -> bool {
        if !self.is_due(now, fps) {
            return false;
        }
        self.record(now, fps);
        true
    }

    pub(crate) fn reset(&mut self) {
        self.next_due = None;
    }
}

struct LastPicture {
    image: DmaBufImage,
    _memory: OwnedFd,
}

impl LastPicture {
    fn keep(mut image: DmaBufImage) -> Option<Self> {
        // SAFETY: the caller holds the PipeWire buffer that owns `fd` until this returns.
        let memory = unsafe { BorrowedFd::borrow_raw(image.fd) }
            .try_clone_to_owned()
            .ok()?;
        image.fd = memory.as_raw_fd();
        Some(Self {
            image,
            _memory: memory,
        })
    }
}

// Fields drop in order: listeners before what they listen to.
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
                            // Reconnecting can re-enter this callback under PipeWire's lock.
                            let retry = retry.clone();
                            std::thread::spawn(move || retry.send(Control::Reconnect).ok());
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
                        // Disconnecting pauses the stream first, so only a new connection ends it.
                        StreamState::Connecting => {
                            state.reconnecting = false;
                            return;
                        }
                        _ => return,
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
        // Connecting runs the state callback, so release the borrow first.
        let (fps, dmabuf) = {
            let mut state = state.borrow_mut();
            let dmabuf = state.dmabuf_layouts();
            state.mapped_buffers = dmabuf.is_empty();
            (state.fps, dmabuf)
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

#[derive(PartialEq, Eq)]
enum SendOutcome {
    Sent,
    Skipped,
    Reconnect,
}

impl State {
    fn dmabuf_layouts(&self) -> Vec<(PixelFormat, Vec<u64>)> {
        self.gpu
            .as_ref()
            .map_or_default(|gpu| gpu.layouts().to_vec())
    }

    fn process(&mut self, stream: &Stream) -> Next {
        let mut newest = None;
        while let Some(buffer) = stream.dequeue_buffer() {
            newest = Some(buffer);
        }
        let now = Instant::now();
        if let (Some(mut buffer), Some(format)) = (newest, self.format)
            && self.gate.is_due(now, self.fps)
        {
            match self.send(&mut buffer, format) {
                SendOutcome::Sent => self.gate.record(now, self.fps),
                SendOutcome::Skipped => {}
                SendOutcome::Reconnect => return Next::Reconnect,
            }
        }
        Next::Continue
    }

    fn apply_settings(&mut self) -> Next {
        let settings = self.publisher.settings();
        if settings.resolution != self.resolution {
            self.resolution = settings.resolution;
            let last = self.last.take();
            let resent = last
                .as_ref()
                .is_some_and(|last| self.convert(&last.image) == SendOutcome::Sent);
            self.last = last;
            if !resent {
                return Next::Reconnect;
            }
        }
        if settings.frame_rate.fps() == self.fps {
            Next::Continue
        } else {
            Next::Reconnect
        }
    }

    fn convert(&mut self, image: &DmaBufImage) -> SendOutcome {
        let Some(gpu) = self.gpu.as_mut() else {
            return SendOutcome::Skipped;
        };
        let settings = self.publisher.settings();
        let want_gpu = crate::codec::will_encode_on_gpu(settings.encoder);
        let Some(frame) = gpu.convert(image, settings.resolution, want_gpu) else {
            eprintln!("voice: the GPU could not convert the screen; using the CPU");
            self.gpu = None;
            return SendOutcome::Reconnect;
        };
        self.publisher.send(settings.resolution, frame);
        SendOutcome::Sent
    }

    fn send(&mut self, buffer: &mut pw::buffer::Buffer<'_>, format: Format) -> SendOutcome {
        if buffer.find_meta::<MetaHeader>().is_some_and(|header| {
            header
                .flags()
                .intersects(MetaHeaderFlags::CORRUPTED | MetaHeaderFlags::GAP)
        }) {
            return SendOutcome::Skipped;
        }
        let crop = buffer
            .find_meta::<MetaVideoCrop>()
            .map(|meta| meta.meta_region())
            .filter(|region| region.is_valid());
        let (x, y, width, height) = match crop {
            Some(region) => {
                let (Ok(x), Ok(y)) = (
                    u32::try_from(region.position().x),
                    u32::try_from(region.position().y),
                ) else {
                    return SendOutcome::Skipped;
                };
                let size = region.size();
                if x.checked_add(size.width)
                    .is_none_or(|end| end > format.width)
                    || y.checked_add(size.height)
                        .is_none_or(|end| end > format.height)
                {
                    return SendOutcome::Skipped;
                }
                (x, y, size.width, size.height)
            }
            None => (0, 0, format.width, format.height),
        };
        let Some(data) = buffer.datas_mut().first_mut() else {
            return SendOutcome::Skipped;
        };
        let chunk = data.chunk();
        let (offset, size) = (chunk.offset(), chunk.size());
        let Ok(stride) = u32::try_from(chunk.stride()) else {
            return SendOutcome::Skipped;
        };
        let Some(crop_offset) = y
            .checked_mul(stride)
            .and_then(|row| row.checked_add(x.checked_mul(4)?))
        else {
            return SendOutcome::Skipped;
        };
        if stride / 4 < format.width
            || chunk.flags().contains(ChunkFlags::CORRUPTED)
            || chunk.as_raw().flags & spa::sys::SPA_CHUNK_FLAG_EMPTY as i32 != 0
        {
            return SendOutcome::Skipped;
        }
        if data.type_() == DataType::DmaBuf {
            let (Some(modifier), Some(dmabuf_offset)) =
                (format.modifier, data.as_raw().mapoffset.checked_add(offset))
            else {
                return SendOutcome::Skipped;
            };
            let image = DmaBufImage {
                fd: data.fd(),
                offset: dmabuf_offset,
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
                modifier,
            };
            let outcome = self.convert(&image);
            if outcome == SendOutcome::Sent {
                self.last = LastPicture::keep(image);
            }
            outcome
        } else {
            let Some(bytes) = data.data() else {
                if !self.mapped_buffers {
                    eprintln!(
                        "voice: shared-memory cast arrived without mapped buffers; reconnecting"
                    );
                    self.gpu = None;
                    return SendOutcome::Reconnect;
                }
                return SendOutcome::Skipped;
            };
            let (Ok(start), Ok(len)) = (usize::try_from(offset), usize::try_from(size)) else {
                return SendOutcome::Skipped;
            };
            let Some(pixels) = start
                .checked_add(crop_offset as usize)
                .zip(start.checked_add(len))
                .and_then(|(lo, hi)| bytes.get(lo..hi))
            else {
                return SendOutcome::Skipped;
            };
            let image = RgbImage {
                pixels,
                stride,
                width,
                height,
                format: format.pixels,
            };
            let resolution = self.publisher.settings().resolution;
            let Some(buffer) = self.cpu.convert(&image, resolution) else {
                return SendOutcome::Skipped;
            };
            self.publisher.send(resolution, buffer);
            SendOutcome::Sent
        }
    }
}

fn reconnect(stream: &Stream, node: u32, state: &RefCell<State>) -> Result<(), pw::Error> {
    let (fps, dmabuf) = {
        let mut state = state.borrow_mut();
        state.reconnecting = true;
        state.format = None;
        state.gate.reset();
        let settings = state.publisher.settings();
        state.fps = settings.frame_rate.fps();
        state.resolution = settings.resolution;
        let dmabuf = state.dmabuf_layouts();
        state.mapped_buffers = dmabuf.is_empty();
        (state.fps, dmabuf)
    };
    // Both run the state callback, so the state must not be borrowed.
    stream.disconnect()?;
    connect(stream, node, fps, &dmabuf)
}

// MAP_BUFFERS on a DMA-BUF maps VRAM into CPU memory.
pub(crate) fn connect_flags(dmabuf: &[(PixelFormat, Vec<u64>)]) -> StreamFlags {
    if dmabuf.is_empty() {
        StreamFlags::AUTOCONNECT | StreamFlags::MAP_BUFFERS
    } else {
        StreamFlags::AUTOCONNECT
    }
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
        connect_flags(dmabuf),
        &mut params,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn simulate(compositor_hz: u32, target_fps: u32, seconds: u32) -> u32 {
        let mut gate = FrameGate::default();
        let start = Instant::now();
        let ticks = compositor_hz * seconds;
        let mut accepted = 0u32;
        for i in 0..ticks {
            let now = start + Duration::from_secs_f64(f64::from(i) / f64::from(compositor_hz));
            if gate.allow(now, target_fps) {
                accepted += 1;
            }
        }
        accepted
    }

    #[test]
    fn frame_gate_hits_exact_cadence_on_high_hz_displays() {
        assert_eq!(simulate(240, 30, 1), 30);
        assert_eq!(simulate(240, 15, 1), 15);
        assert_eq!(simulate(240, 60, 1), 60);
        assert_eq!(simulate(144, 60, 1), 60);
        assert_eq!(simulate(144, 30, 1), 30);
        assert_eq!(simulate(144, 15, 1), 15);
        assert_eq!(simulate(60, 60, 1), 60);
        assert_eq!(simulate(60, 30, 1), 30);
    }

    #[test]
    fn frame_gate_absorbs_matching_refresh_jitter() {
        let mut gate = FrameGate::default();
        let start = Instant::now();
        let mut accepted = 0u32;
        for i in 0..60u32 {
            let nominal_ms = f64::from(i) * (1000.0 / 60.0);
            let jitter_ms = if i == 0 {
                0.0
            } else if i % 2 == 1 {
                -1.2
            } else {
                1.2
            };
            let now = start + Duration::from_secs_f64((nominal_ms + jitter_ms) / 1000.0);
            if gate.allow(now, 60) {
                accepted += 1;
            }
        }
        assert_eq!(accepted, 60);
    }

    #[test]
    fn frame_gate_does_not_burst_after_idle_pause() {
        let mut gate = FrameGate::default();
        let t0 = Instant::now();
        assert!(gate.allow(t0, 30));
        let t_resume = t0 + Duration::from_secs(5);
        assert!(gate.allow(t_resume, 30));
        assert!(!gate.allow(t_resume + Duration::from_millis(4), 30));
        assert!(!gate.allow(t_resume + Duration::from_millis(20), 30));
        assert!(gate.allow(t_resume + Duration::from_millis(33), 30));
    }
}
