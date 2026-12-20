//! Reads the portal's cast from PipeWire: DMA-BUFs converted on the GPU when
//! it can, shared memory converted on the CPU otherwise.

use std::cell::RefCell;
use std::os::fd::OwnedFd;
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

use super::cpu::{CpuConverter, PixelFormat, RgbImage};
use super::formats::{self, Format};
use super::gpu::{DmaBufImage, GpuConverter, Region};
use super::publisher::Publisher;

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
    let state = Rc::new(RefCell::new(State {
        publisher,
        gpu: GpuConverter::new(),
        cpu: CpuConverter::default(),
        format: None,
        fps,
        gate: FrameGate::default(),
        mapped_buffers: false,
        reconnecting: false,
    }));
    let capture = match Capture::open(remote, node, &state, sender) {
        Ok(capture) => capture,
        Err(error) => {
            tracing::error!("voice: could not read the screen cast: {error}");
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
                    tracing::error!("voice: could not read the screen cast: {error}");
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
    /// Drops excess compositor frames before GPU/CPU conversion.
    gate: FrameGate,
    /// Whether PipeWire was asked to `mmap` buffers (`MAP_BUFFERS`).
    mapped_buffers: bool,
    /// Set while the stream disconnects to connect again, which is not the
    /// cast ending.
    reconnecting: bool,
}

/// Rate-limits incoming PipeWire frames to the configured share FPS before
/// running GPU or CPU color conversion and scaling.
///
/// Uses a phase-locked deadline with a 10% jitter margin so non-integer
/// refresh ratios (e.g. 144 Hz -> 60 fps or 30 fps) hit the exact target
/// cadence without dropping to 48 fps, while clamping after idle pauses so
/// frames never burst.
#[derive(Debug, Default)]
pub(crate) struct FrameGate {
    next_due: Option<Instant>,
}

impl FrameGate {
    #[inline]
    fn period(fps: u32) -> Duration {
        Duration::from_secs_f64(1.0 / fps.max(1) as f64)
    }

    #[inline]
    fn margin(period: Duration) -> Duration {
        (period / 10).min(Duration::from_millis(2))
    }

    /// Returns `true` if a frame arriving at `now` should be converted.
    #[inline]
    pub(crate) fn is_due(&self, now: Instant, fps: u32) -> bool {
        let Some(due) = self.next_due else {
            return true;
        };
        let margin = Self::margin(Self::period(fps));
        now >= due.checked_sub(margin).unwrap_or(due)
    }

    /// Advances the gate after a frame at `now` was converted and sent.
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
                            tracing::warn!("voice: GPU cast negotiation failed ({error}); retrying in shared memory");
                            state.reconnecting = true;
                            // Reconnect may synchronously enter this callback while
                            // PipeWire holds the control channel mutex.
                            let retry = retry.clone();
                            crate::runtime::RUNTIME.spawn_blocking(move || retry.send(Control::Reconnect).ok());
                            return;
                        }
                        StreamState::Error(error) => {
                            tracing::error!(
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
                        tracing::warn!("voice: could not set up the screen cast's buffers: {error}");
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
    /// What DMA-BUFs to ask for: none once the GPU gave up.
    fn dmabuf_layouts(&self) -> Vec<(PixelFormat, Vec<u64>)> {
        self.gpu
            .as_ref()
            .map(|gpu| gpu.layouts().to_vec())
            .unwrap_or_default()
    }

    /// Sends the newest frame when due and drops older or rate-limited ones,
    /// returning them to the compositor without running conversion.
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
        if self.publisher.settings().frame_rate.fps() != self.fps {
            Next::Reconnect
        } else {
            Next::Continue
        }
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
        let settings = self.publisher.settings();
        let resolution = settings.resolution;
        if data.type_() == DataType::DmaBuf {
            let (Some(gpu), Some(modifier), Some(dmabuf_offset)) = (
                self.gpu.as_mut(),
                format.modifier,
                data.as_raw().mapoffset.checked_add(offset),
            ) else {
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
            let want_gpu = crate::voice::video::will_encode_on_gpu(settings.encoder);
            let Some(frame) = gpu.convert(&image, resolution, want_gpu) else {
                tracing::warn!("voice: the GPU could not convert the screen; using the CPU");
                self.gpu = None;
                return SendOutcome::Reconnect;
            };
            self.publisher.send(resolution, frame);
            SendOutcome::Sent
        } else {
            let Some(bytes) = data.data() else {
                if !self.mapped_buffers {
                    tracing::warn!(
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
            let Some(buffer) = self.cpu.convert(&image, resolution) else {
                return SendOutcome::Skipped;
            };
            self.publisher.send(resolution, buffer);
            SendOutcome::Sent
        }
    }
}

/// Connects again with the current frame rate, and without DMA-BUFs once
/// the GPU gave up.
fn reconnect(stream: &Stream, node: u32, state: &RefCell<State>) -> Result<(), pw::Error> {
    let (fps, dmabuf) = {
        let mut state = state.borrow_mut();
        state.reconnecting = true;
        state.format = None;
        state.gate.reset();
        state.fps = state.publisher.settings().frame_rate.fps();
        let dmabuf = state.dmabuf_layouts();
        state.mapped_buffers = dmabuf.is_empty();
        (state.fps, dmabuf)
    };
    // Both run the state callback, so the state must not be borrowed here.
    stream.disconnect()?;
    connect(stream, node, fps, &dmabuf)
}

/// Only ask PipeWire to `mmap()` buffers on the shared-memory CPU path.
/// Passing `MAP_BUFFERS` for DMA-BUFs forces the DRM driver to map VRAM
/// buffers into CPU address space even though `vapostproc`/`glupload` only
/// needs the file descriptor.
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
        // Alternating -1.2 ms / +1.2 ms jitter around 60 Hz (16.67 ms).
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
        // 5 seconds of idle screen, then rapid 240 Hz burst.
        let t_resume = t0 + Duration::from_secs(5);
        assert!(gate.allow(t_resume, 30));
        // 4 ms later (240 Hz tick) must be rejected — no catch-up burst.
        assert!(!gate.allow(t_resume + Duration::from_millis(4), 30));
        assert!(!gate.allow(t_resume + Duration::from_millis(20), 30));
        assert!(gate.allow(t_resume + Duration::from_millis(33), 30));
    }

    #[test]
    fn connect_flags_skip_map_buffers_for_dmabuf() {
        let dmabuf = vec![(PixelFormat::Bgrx, vec![0u64])];
        let gpu_flags = connect_flags(&dmabuf);
        assert!(gpu_flags.contains(StreamFlags::AUTOCONNECT));
        assert!(!gpu_flags.contains(StreamFlags::MAP_BUFFERS));

        let cpu_flags = connect_flags(&[]);
        assert!(cpu_flags.contains(StreamFlags::AUTOCONNECT));
        assert!(cpu_flags.contains(StreamFlags::MAP_BUFFERS));
    }
}

#[cfg(test)]
mod bench {
    use std::hint::black_box;
    use std::time::{Duration, Instant};

    use super::*;
    use crate::voice::share_settings::Resolution;

    fn run_capture_sim(
        pixels: &[u8],
        width: u32,
        height: u32,
        compositor_hz: u32,
        target_fps: u32,
    ) -> (f64, u32) {
        let mut cpu = CpuConverter::default();
        let mut gate = FrameGate::default();
        let image = RgbImage {
            pixels,
            stride: width * 4,
            width,
            height,
            format: PixelFormat::Bgrx,
        };
        let sim_start = Instant::now();
        let wall = Instant::now();
        let mut converted = 0u32;
        for tick in 0..compositor_hz {
            let now =
                sim_start + Duration::from_secs_f64(f64::from(tick) / f64::from(compositor_hz));
            if gate.is_due(now, target_fps) {
                let frame = cpu.convert(&image, Resolution::P1080).unwrap();
                black_box(frame);
                gate.record(now, target_fps);
                converted += 1;
            }
        }
        (wall.elapsed().as_secs_f64() * 1e3, converted)
    }

    #[test]
    #[ignore]
    fn capture_fps_gate_benchmark() {
        let (w, h) = (2560u32, 1440u32);
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        for (i, b) in pixels.iter_mut().enumerate() {
            *b = (i.wrapping_mul(31) & 0xff) as u8;
        }
        // Warm up CPU caches / allocator.
        let mut warm = CpuConverter::default();
        black_box(
            warm.convert(
                &RgbImage {
                    pixels: &pixels,
                    stride: w * 4,
                    width: w,
                    height: h,
                    format: PixelFormat::Bgrx,
                },
                Resolution::P1080,
            )
            .unwrap(),
        );

        let (hz240_30_ms, hz240_30_frames) = run_capture_sim(&pixels, w, h, 240, 30);
        let (hz240_15_ms, hz240_15_frames) = run_capture_sim(&pixels, w, h, 240, 15);
        let (hz144_30_ms, hz144_30_frames) = run_capture_sim(&pixels, w, h, 144, 30);
        let (hz144_60_ms, hz144_60_frames) = run_capture_sim(&pixels, w, h, 144, 60);
        let dmabuf_maps =
            connect_flags(&[(PixelFormat::Bgrx, vec![0])]).contains(StreamFlags::MAP_BUFFERS);

        println!(
            "BENCH {{\"hz240_to_30_ms\":{:.3},\"hz240_to_30_frames\":{},\"hz240_to_15_ms\":{:.3},\"hz240_to_15_frames\":{},\"hz144_to_30_ms\":{:.3},\"hz144_to_30_frames\":{},\"hz144_to_60_ms\":{:.3},\"hz144_to_60_frames\":{},\"dmabuf_map_buffers\":{}}}",
            hz240_30_ms,
            hz240_30_frames,
            hz240_15_ms,
            hz240_15_frames,
            hz144_30_ms,
            hz144_30_frames,
            hz144_60_ms,
            hz144_60_frames,
            dmabuf_maps,
        );
    }
}
