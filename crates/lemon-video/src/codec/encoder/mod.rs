mod elements;

use super::backend::{Backend, same_va_display};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::capture::{CapturedFrame, FrameData};
use crate::settings::Encoder;
use anyhow::{Context, Result, anyhow};
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use gstreamer_video as gst_video;

pub struct EncodedVideoPacket {
    pub data: Arc<[u8]>,
    pub pts_ns: u64,
    pub is_keyframe: bool,
    pub encode_time: Duration,
}

pub struct VideoEncoder {
    pipeline: gst::Pipeline,
    appsrc: gst_app::AppSrc,
    appsink: gst_app::AppSink,
    encoder: gst::Element,
    va_context: Option<gst::Context>,
    backend: Backend,
    cpu_caps: gst::Caps,
    active_caps: Mutex<Option<gst::Caps>>,
    last_gpu_caps_ptr: AtomicU64,
    implementation: String,
    size: (u32, u32),
    fps: u32,
    pushed_frames: AtomicU64,
}

impl VideoEncoder {
    pub fn new(
        setting: Encoder,
        width: u32,
        height: u32,
        fps: u32,
        bitrate_bps: u64,
    ) -> Result<Self> {
        Self::new_with_va_context(setting, width, height, fps, bitrate_bps, None)
    }

    pub fn new_with_va_context(
        setting: Encoder,
        width: u32,
        height: u32,
        fps: u32,
        bitrate_bps: u64,
        va_context: Option<&gst::Context>,
    ) -> Result<Self> {
        gst::init()?;

        let backend = Backend::select(setting);

        Self::open(backend, width, height, fps, bitrate_bps, va_context)
    }

    pub fn software(
        setting: Encoder,
        width: u32,
        height: u32,
        fps: u32,
        bitrate_bps: u64,
    ) -> Result<Self> {
        gst::init()?;
        let backend = Backend::software(setting);
        Self::open(backend, width, height, fps, bitrate_bps, None)
    }

    pub fn software_only(&self) -> bool {
        self.backend.is_software()
    }

    fn open(
        backend: Backend,
        width: u32,
        height: u32,
        fps: u32,
        bitrate_bps: u64,
        va_context: Option<&gst::Context>,
    ) -> Result<Self> {
        let pipeline = gst::Pipeline::new();
        let appsrc = gst_app::AppSrc::builder()
            .name("vid_src")
            .format(gst::Format::Time)
            .is_live(true)
            .do_timestamp(false)
            .build();

        let src_caps = gst_video::VideoInfo::builder(gst_video::VideoFormat::Nv12, width, height)
            .fps(gst::Fraction::new(fps as i32, 1))
            .build()?
            .to_caps()?;

        let encoder = elements::encoder(backend, width, fps, bitrate_bps)?;
        let appsink = gst_app::AppSink::builder()
            .name("vid_sink")
            .sync(false)
            .drop(false)
            .build();

        let mut chain: Vec<gst::Element> = vec![appsrc.clone().upcast()];
        if backend.is_software() {
            chain.push(gst::ElementFactory::make("videoconvert").build()?);
        }
        chain.push(encoder.clone());
        chain.extend(elements::output_filters(backend)?);
        chain.push(appsink.clone().upcast());

        pipeline.add_many(&chain)?;
        gst::Element::link_many(&chain)?;
        let va_context = va_context.filter(|_| backend.is_vaapi()).cloned();
        if let Some(ctx) = &va_context {
            pipeline.set_context(ctx);
        }

        pipeline
            .set_state(gst::State::Playing)
            .inspect_err(|_| {
                let _ = pipeline.set_state(gst::State::Null);
            })
            .context("start video encoder pipeline")?;

        Ok(Self {
            pipeline,
            appsrc,
            appsink,
            encoder,
            va_context,
            backend,
            cpu_caps: src_caps,
            active_caps: Mutex::new(None),
            last_gpu_caps_ptr: AtomicU64::new(0),
            implementation: elements::implementation(backend),
            size: (width, height),
            fps,
            pushed_frames: AtomicU64::new(0),
        })
    }

    pub fn implementation(&self) -> &str {
        &self.implementation
    }

    pub fn set_bitrate(&self, bitrate_bps: u64) {
        elements::set_bitrate(self.backend, &self.encoder, bitrate_bps);
    }

    pub fn force_keyframe(&self) {
        let ev = gst_video::UpstreamForceKeyUnitEvent::builder()
            .all_headers(true)
            .build();
        if let Some(pad) = self.encoder.static_pad("src") {
            pad.send_event(ev);
        }
    }

    fn ensure_caps(&self, caps: &gst::Caps) {
        let mut active = self.active_caps.lock().unwrap();
        if active.as_ref() != Some(caps) {
            self.appsrc.set_caps(Some(caps));
            *active = Some(caps.clone());
        }
    }

    pub fn encode_frame(&mut self, frame: &CapturedFrame) -> Result<EncodedVideoPacket> {
        match &frame.data {
            FrameData::Gpu { sample, va_context } => {
                if !self.backend.is_vaapi() {
                    let bytes = crate::preview::pixels::packed_nv12(frame)
                        .context("could not map VA frame for software encoding")?;
                    self.last_gpu_caps_ptr.store(0, Ordering::Relaxed);
                    self.ensure_caps(&self.cpu_caps);
                    return self.encode_buffer(self.packed_buffer(bytes)?);
                }
                if !same_va_display(self.va_context.as_ref(), Some(va_context)) {
                    return Err(anyhow!("VA-API display context changed"));
                }
                let src_caps = sample
                    .caps()
                    .ok_or_else(|| anyhow!("GPU sample missing caps"))?;
                let caps_ptr = src_caps.as_ptr() as usize as u64;
                if self.last_gpu_caps_ptr.load(Ordering::Relaxed) != caps_ptr {
                    let mut caps = src_caps.to_owned();
                    if let Some(structure) = caps.make_mut().structure_mut(0) {
                        structure.set("framerate", gst::Fraction::new(self.fps as i32, 1));
                    }
                    self.ensure_caps(&caps);
                    self.last_gpu_caps_ptr.store(caps_ptr, Ordering::Relaxed);
                }
                let src_buf = sample
                    .buffer()
                    .ok_or_else(|| anyhow!("GPU sample missing buffer"))?;
                let buf = src_buf.copy();
                self.encode_buffer(buf)
            }
            FrameData::Cpu(nv12) => {
                self.last_gpu_caps_ptr.store(0, Ordering::Relaxed);
                self.ensure_caps(&self.cpu_caps);
                self.encode_buffer(self.packed_buffer(nv12.clone())?)
            }
        }
    }

    pub fn encode_nv12(&self, nv12_bytes: &[u8]) -> Result<EncodedVideoPacket> {
        self.last_gpu_caps_ptr.store(0, Ordering::Relaxed);
        self.ensure_caps(&self.cpu_caps);
        self.encode_buffer(self.packed_buffer(nv12_bytes.to_vec())?)
    }

    // GStreamer pads rows to 4 bytes unless the buffer says otherwise.
    fn packed_buffer(&self, nv12: impl Into<bytes::Bytes>) -> Result<gst::Buffer> {
        let (width, height) = self.size;
        let mut buf = gst::Buffer::from_slice(nv12.into());
        gst_video::VideoMeta::add_full(
            buf.get_mut().unwrap(),
            gst_video::VideoFrameFlags::empty(),
            gst_video::VideoFormat::Nv12,
            width,
            height,
            &[0, (width * height) as usize],
            &[width as i32; 2],
        )?;
        Ok(buf)
    }

    fn encode_buffer(&self, mut buf: gst::Buffer) -> Result<EncodedVideoPacket> {
        let frame_idx = self.pushed_frames.fetch_add(1, Ordering::Relaxed);
        let pts_ns = frame_idx * 1_000_000_000 / u64::from(self.fps);
        let dur_ns = 1_000_000_000 / u64::from(self.fps);
        {
            let buf_mut = buf.get_mut().unwrap();
            buf_mut.set_pts(gst::ClockTime::from_nseconds(pts_ns));
            buf_mut.set_duration(gst::ClockTime::from_nseconds(dur_ns));
        }

        let started = Instant::now();
        self.appsrc
            .push_buffer(buf)
            .map_err(|e| anyhow!("appsrc push_buffer: {e:?}"))?;

        let sample = self.pull(started + Duration::from_secs(2))?;
        let encode_time = started.elapsed();

        let out_buf = sample
            .buffer()
            .ok_or_else(|| anyhow!("empty encoder sample"))?;
        let map = out_buf.map_readable()?;

        Ok(EncodedVideoPacket {
            data: Arc::from(map.as_slice()),
            pts_ns: out_buf.pts().map_or(pts_ns, gst::ClockTime::nseconds),
            is_keyframe: !out_buf.flags().contains(gst::BufferFlags::DELTA_UNIT),
            encode_time,
        })
    }

    fn pull(&self, deadline: Instant) -> Result<gst::Sample> {
        let bus = self.pipeline.bus().context("encoder pipeline has no bus")?;
        loop {
            if let Some(sample) = self
                .appsink
                .try_pull_sample(gst::ClockTime::from_mseconds(10))
            {
                return Ok(sample);
            }
            if let Some(message) = bus.pop_filtered(&[gst::MessageType::Error])
                && let gst::MessageView::Error(error) = message.view()
            {
                return Err(anyhow!("encoder failed: {}", error.error()));
            }
            if Instant::now() >= deadline {
                return Err(anyhow!("encoder timed out waiting for packet"));
            }
        }
    }
}

impl Drop for VideoEncoder {
    fn drop(&mut self) {
        let _ = self.pipeline.set_state(gst::State::Null);
    }
}
