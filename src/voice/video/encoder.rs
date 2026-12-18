//! GStreamer encoder pipeline, pacing limits and input memory negotiation.
use super::backend::{Backend, same_va_display};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::voice::screen_capture::{CapturedFrame, FrameData};
use crate::voice::share_settings::Encoder;
use anyhow::{Context, Result, anyhow};
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use gstreamer_video as gst_video;

/// Keyframes come when a viewer asks for one. This is the longest gap the
/// AV1 encoder allows between them.
const AV1_KEY_INT_MAX: u32 = 1024;

/// A quarter second of video bounds how far one frame (a keyframe, a scroll)
/// can burst over the average before the pacer has to queue it.
/// Worker thread count for software video encoders (VP9, AV1).
/// Kept conservative so software fallback does not starve games or voice.
fn sw_video_threads() -> u32 {
    std::thread::available_parallelism()
        .map(|n| n.get().clamp(2, 4) as u32)
        .unwrap_or(2)
}

fn cpb_kbits(bitrate_kbps: u32) -> u32 {
    bitrate_kbps / 4
}

/// The encoder reports whether the packet can restart a broken prediction chain.
pub struct EncodedVideoPacket {
    pub data: Arc<[u8]>,
    #[cfg(test)]
    pub pts_ns: u64,
    pub is_keyframe: bool,
    #[cfg(test)]
    pub encode_time: Duration,
}

fn make_nv_encoder(factory: &str, bitrate_kbps: u32, gop: u32) -> Result<gst::Element> {
    let enc = gst::ElementFactory::make(factory)
        .name("vid_enc")
        .build()
        .with_context(|| format!("create {factory}"))?;
    enc.set_property("bitrate", bitrate_kbps);
    if enc.has_property("rc-mode") {
        enc.set_property_from_str("rc-mode", "cbr");
    }
    if enc.has_property("preset") {
        enc.set_property_from_str("preset", "p4");
    }
    if enc.has_property("tune") {
        enc.set_property_from_str("tune", "ultra-low-latency");
    }
    if enc.has_property("zerolatency") {
        enc.set_property_from_str("zerolatency", "true");
    }
    if enc.has_property("zero-reorder-delay") {
        enc.set_property_from_str("zero-reorder-delay", "true");
    }
    if enc.has_property("b-frames") {
        enc.set_property_from_str("b-frames", "0");
    }
    if enc.has_property("bframes") {
        enc.set_property_from_str("bframes", "0");
    }
    if enc.has_property("gop-size") {
        enc.set_property_from_str("gop-size", &gop.to_string());
    }
    if enc.has_property("vbv-buffer-size") {
        enc.set_property("vbv-buffer-size", cpb_kbits(bitrate_kbps));
    }
    if enc.has_property("repeat-sequence-header") {
        enc.set_property_from_str("repeat-sequence-header", "true");
    }
    Ok(enc)
}

/// Hardware/software GStreamer video encoder taking zero-copy NV12 DMA-BUF
/// frames or tightly packed CPU NV12 frames and emitting complete Annex-B
/// H.264 AUs / AV1 OBUs / VP9 frames for `str0m`.
pub struct VideoEncoder {
    pipeline: gst::Pipeline,
    appsrc: gst_app::AppSrc,
    appsink: gst_app::AppSink,
    encoder: gst::Element,
    va_context: Option<gst::Context>,
    backend: Backend,
    cpu_caps: gst::Caps,
    active_caps: Mutex<Option<gst::Caps>>,
    /// Pointer identity of the last `FrameData::Gpu` sample caps pushed to
    /// `appsrc`, avoiding per-frame `gst::Caps` cloning and deep comparison.
    last_gpu_caps_ptr: AtomicU64,
    implementation: String,
    fps: u32,
    pushed_frames: AtomicU64,
}

impl VideoEncoder {
    #[cfg(test)]
    pub fn new(
        setting: Encoder,
        width: u32,
        height: u32,
        fps: u32,
        bitrate_bps: u64,
    ) -> Result<Self> {
        Self::new_with_va_context(setting, width, height, fps, bitrate_bps, None)
    }

    /// Creates an encoder optionally bound to `va_context` (`gst.va.display.handle`)
    /// so it shares the `GstVaDisplay` of the `vapostproc` pipeline producing
    /// `FrameData::Gpu` (`memory:VAMemory`) frames.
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

        let bitrate_kbps = (bitrate_bps / 1000).max(100) as u32;

        let (encoder, implementation) = match backend {
            Backend::VaH264 => {
                let enc = gst::ElementFactory::make("vah264enc")
                    .name("vid_enc")
                    .property("bitrate", bitrate_kbps)
                    .property("cpb-size", cpb_kbits(bitrate_kbps))
                    .property("b-frames", 0u32)
                    .property("ref-frames", 1u32)
                    .property("key-int-max", fps * 10)
                    .property("target-usage", 7u32)
                    .property_from_str("rate-control", "cbr")
                    .build()
                    .context("create vah264enc")?;
                if enc.has_property("b-pyramid") {
                    enc.set_property("b-pyramid", false);
                }
                (enc, "VAAPI H264 (GStreamer)".to_owned())
            }
            // CBR: in VBR, AMD's encoder ignores the buffer size for keyframes and
            // sends 500-800 KB at 1440p whatever the bitrate, which stalls the
            // stream audio behind it for seconds. The filler goes in padding OBUs,
            // which str0m's packetizer drops, so a still screen sends almost nothing.
            Backend::VaAv1 => {
                let enc = gst::ElementFactory::make("vaav1enc")
                    .name("vid_enc")
                    .property("bitrate", bitrate_kbps)
                    .property("cpb-size", cpb_kbits(bitrate_kbps))
                    .property("ref-frames", 1u32)
                    .property("key-int-max", AV1_KEY_INT_MAX)
                    .property("target-usage", 7u32)
                    .property_from_str("rate-control", "cbr")
                    .build()
                    .context("create vaav1enc")?;
                // Disable future references / golden-frame reordering so frames
                // always leave the encoder in capture order.
                if enc.has_property("hierarchical-level") {
                    enc.set_property("hierarchical-level", 1u32);
                }
                if enc.has_property("gf-group-size") {
                    enc.set_property("gf-group-size", 1u32);
                }
                (enc, "VAAPI AV1 (GStreamer)".to_owned())
            }
            Backend::VaVp9 => {
                let enc = gst::ElementFactory::make("vavp9enc")
                    .name("vid_enc")
                    .property("bitrate", bitrate_kbps)
                    .property("key-int-max", fps * 10)
                    .property("target-usage", 7u32)
                    .build()
                    .context("create vavp9enc")?;
                if enc.has_property("ref-frames") {
                    enc.set_property("ref-frames", 1u32);
                }
                if enc.has_property("hierarchical-level") {
                    enc.set_property("hierarchical-level", 1u32);
                }
                if enc.has_property("gf-group-size") {
                    enc.set_property("gf-group-size", 1u32);
                }
                (enc, "VAAPI VP9 (GStreamer)".to_owned())
            }
            Backend::NvH264(factory) => (
                make_nv_encoder(factory, bitrate_kbps, fps * 10)?,
                format!("NVENC H264 ({factory})"),
            ),
            Backend::NvAv1(factory) => (
                make_nv_encoder(factory, bitrate_kbps, AV1_KEY_INT_MAX)?,
                format!("NVENC AV1 ({factory})"),
            ),
            Backend::OpenH264 => {
                let enc = gst::ElementFactory::make("openh264enc")
                    .name("vid_enc")
                    .property("bitrate", bitrate_bps.min(u32::MAX as u64) as u32)
                    .property("gop-size", fps * 10)
                    .property_from_str("usage-type", "screen")
                    .property_from_str("rate-control", "bitrate")
                    .build()
                    .context("create openh264enc")?;
                (enc, "OpenH264 (GStreamer)".to_owned())
            }
            Backend::Vp9Sw => {
                let threads = sw_video_threads() as i32;
                let tile_cols = if width >= 1280 { 2i32 } else { 1i32 };
                let enc = gst::ElementFactory::make("vp9enc")
                    .name("vid_enc")
                    .property("target-bitrate", bitrate_bps.min(i32::MAX as u64) as i32)
                    .property("deadline", 1i64)
                    .property("cpu-used", 8i32)
                    .property("lag-in-frames", 0i32)
                    .property("row-mt", true)
                    .property("keyframe-max-dist", (fps * 10) as i32)
                    .property_from_str("end-usage", "cbr")
                    .build()
                    .context("create vp9enc")?;
                if enc.has_property("threads") {
                    enc.set_property("threads", threads);
                }
                if enc.has_property("tile-columns") {
                    enc.set_property("tile-columns", tile_cols);
                }
                if enc.has_property("auto-alt-ref") {
                    enc.set_property("auto-alt-ref", false);
                }
                (enc, "libvpx VP9 (GStreamer)".to_owned())
            }
            Backend::Av1Sw => {
                let threads = sw_video_threads();
                let enc = gst::ElementFactory::make("av1enc")
                    .name("vid_enc")
                    .property("target-bitrate", bitrate_kbps)
                    .property("cpu-used", 8i32)
                    .property("lag-in-frames", 0u32)
                    .property_from_str("usage-profile", "realtime")
                    .build()
                    .context("create av1enc")?;
                if enc.has_property("threads") {
                    enc.set_property("threads", threads);
                }
                if enc.has_property("row-mt") {
                    enc.set_property("row-mt", true);
                }
                if enc.has_property("tile-columns") {
                    enc.set_property("tile-columns", 2u32);
                }
                (enc, "libaom AV1 (GStreamer)".to_owned())
            }
        };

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

        match backend {
            Backend::VaH264 | Backend::NvH264(_) => {
                chain.push(
                    gst::ElementFactory::make("capsfilter")
                        .property(
                            "caps",
                            gst::Caps::builder("video/x-h264")
                                .field("stream-format", "byte-stream")
                                .field("alignment", "au")
                                .field("profile", "constrained-baseline")
                                .build(),
                        )
                        .build()?,
                );
                chain.push(
                    gst::ElementFactory::make("h264parse")
                        .property("config-interval", -1i32)
                        .build()?,
                );
            }
            Backend::OpenH264 => {
                chain.push(
                    gst::ElementFactory::make("h264parse")
                        .property("config-interval", -1i32)
                        .build()?,
                );
                chain.push(
                    gst::ElementFactory::make("capsfilter")
                        .property(
                            "caps",
                            gst::Caps::builder("video/x-h264")
                                .field("stream-format", "byte-stream")
                                .field("alignment", "au")
                                .build(),
                        )
                        .build()?,
                );
            }
            Backend::VaAv1 | Backend::NvAv1(_) | Backend::Av1Sw => {
                chain.push(
                    gst::ElementFactory::make("capsfilter")
                        .property(
                            "caps",
                            gst::Caps::builder("video/x-av1")
                                .field("stream-format", "obu-stream")
                                .field("alignment", "tu")
                                .build(),
                        )
                        .build()?,
                );
            }
            Backend::VaVp9 | Backend::Vp9Sw => {}
        }
        chain.push(appsink.clone().upcast());

        let refs: Vec<&gst::Element> = chain.iter().collect();
        pipeline.add_many(&refs)?;
        gst::Element::link_many(&refs)?;
        let bound_va = if backend.is_vaapi() {
            va_context.cloned()
        } else {
            None
        };
        if let Some(ctx) = &bound_va {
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
            va_context: bound_va,
            backend,
            cpu_caps: src_caps,
            active_caps: Mutex::new(None),
            last_gpu_caps_ptr: AtomicU64::new(0),
            implementation,
            fps,
            pushed_frames: AtomicU64::new(0),
        })
    }

    pub fn implementation(&self) -> &str {
        &self.implementation
    }

    /// Dynamically retunes the encoder bitrate ceiling in-place without republishing.
    pub fn set_bitrate(&self, bitrate_bps: u64) {
        match self.backend {
            Backend::VaVp9 => {
                let kbps = (bitrate_bps / 1000).max(100) as u32;
                self.encoder.set_property("bitrate", kbps);
            }
            Backend::VaH264 | Backend::VaAv1 => {
                let kbps = (bitrate_bps / 1000).max(100) as u32;
                self.encoder.set_property("bitrate", kbps);
                self.encoder.set_property("cpb-size", cpb_kbits(kbps));
            }
            Backend::NvH264(_) | Backend::NvAv1(_) => {
                let kbps = (bitrate_bps / 1000).max(100) as u32;
                self.encoder.set_property("bitrate", kbps);
                if self.encoder.has_property("vbv-buffer-size") {
                    self.encoder
                        .set_property("vbv-buffer-size", cpb_kbits(kbps));
                }
            }
            Backend::Av1Sw => {
                let kbps = (bitrate_bps / 1000).max(100) as u32;
                self.encoder.set_property("target-bitrate", kbps);
            }
            Backend::OpenH264 => {
                self.encoder
                    .set_property("bitrate", bitrate_bps.min(u32::MAX as u64) as u32);
            }
            Backend::Vp9Sw => {
                self.encoder
                    .set_property("target-bitrate", bitrate_bps.min(i32::MAX as u64) as i32);
            }
        }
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

    /// Encodes a captured frame, keeping GPU `memory:VAMemory` frames zero-copy
    /// in VRAM when backed by a VA-API hardware encoder on the same `GstVaDisplay`.
    pub fn encode_frame(&mut self, frame: &CapturedFrame) -> Result<Option<EncodedVideoPacket>> {
        match &frame.data {
            FrameData::Gpu { sample, va_context } => {
                if !self.backend.is_vaapi() {
                    let bytes = crate::voice::frame_pixels::packed_nv12(frame)
                        .context("could not map VA frame for software encoding")?;
                    self.last_gpu_caps_ptr.store(0, Ordering::Relaxed);
                    self.ensure_caps(&self.cpu_caps);
                    let buf = gst::Buffer::from_slice(bytes::Bytes::from(bytes));
                    return self.encode_buffer(buf).map(Some);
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
                // Shallow copy: shares the underlying GstVaMemory (on the same
                // GstVaDisplay) with a fresh writable header for PTS.
                let buf = src_buf.copy();
                self.encode_buffer(buf).map(Some)
            }
            FrameData::Cpu(nv12) => {
                self.last_gpu_caps_ptr.store(0, Ordering::Relaxed);
                self.ensure_caps(&self.cpu_caps);
                // Zero-copy GstMemory wrapper over the reference-counted Bytes.
                let buf = gst::Buffer::from_slice(nv12.clone());
                self.encode_buffer(buf).map(Some)
            }
        }
    }

    #[cfg(test)]
    pub fn encode_nv12(&self, nv12_bytes: &[u8]) -> Result<EncodedVideoPacket> {
        self.last_gpu_caps_ptr.store(0, Ordering::Relaxed);
        self.ensure_caps(&self.cpu_caps);
        let mut buf = gst::Buffer::with_size(nv12_bytes.len())?;
        {
            let buf_mut = buf.get_mut().unwrap();
            let mut map = buf_mut.map_writable()?;
            map.as_mut_slice().copy_from_slice(nv12_bytes);
        }
        self.encode_buffer(buf)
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
        #[cfg(test)]
        let encode_time = started.elapsed();

        let out_buf = sample
            .buffer()
            .ok_or_else(|| anyhow!("empty encoder sample"))?;
        let map = out_buf.map_readable()?;

        Ok(EncodedVideoPacket {
            data: Arc::from(map.as_slice()),
            #[cfg(test)]
            pts_ns: out_buf.pts().map_or(pts_ns, gst::ClockTime::nseconds),
            is_keyframe: !out_buf.flags().contains(gst::BufferFlags::DELTA_UNIT),
            #[cfg(test)]
            encode_time,
        })
    }

    /// A failed pipeline never produces another packet, so its error ends
    /// the wait instead of the deadline.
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
