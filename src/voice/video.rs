//! GStreamer hardware (VA-API) and software video encoder/decoder pipelines
//! with zero-copy `VAMemory` encode and DMA-BUF decode export.

use std::collections::VecDeque;
use std::str::FromStr as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_allocators as gst_alloc;
use gstreamer_app as gst_app;
use gstreamer_video as gst_video;
use str0m::format::Codec;

use super::screen_capture::{CapturedFrame, FrameData};
use super::share_settings::Encoder;
use super::types::{ColorMatrix, Colorimetry, DmaBufFrame, DmaBufPlane};

/// Whether the local GPU can hardware-encode `codec` via GStreamer VA-API.
pub fn encodes_on_gpu(codec: Codec) -> bool {
    if std::env::var_os("LK_DISABLE_VAAPI_ENCODER").is_some() {
        return false;
    }
    if gst::init().is_err() {
        return false;
    }
    let factory = match codec {
        Codec::H264 => "vah264enc",
        Codec::Av1 => "vaav1enc",
        Codec::Vp9 => "vavp9enc",
        _ => return false,
    };
    gst::ElementFactory::find(factory).is_some()
}

/// Whether `setting` will run on a VA-API hardware encoder (and can therefore
/// ingest zero-copy NV12 `memory:VAMemory` frames straight from `vapostproc`).
pub fn will_encode_on_gpu(setting: Encoder) -> bool {
    match setting {
        Encoder::H264Gpu => encodes_on_gpu(Codec::H264),
        Encoder::Vp9 => encodes_on_gpu(Codec::Vp9),
        Encoder::Av1 => encodes_on_gpu(Codec::Av1),
        Encoder::H264Cpu => false,
    }
}

pub(super) fn same_va_display(a: Option<&gst::Context>, b: Option<&gst::Context>) -> bool {
    let (Some(a), Some(b)) = (a, b) else {
        return false;
    };
    let Ok(da) = a.structure().get::<gst::Object>("gst-display") else {
        return false;
    };
    let Ok(db) = b.structure().get::<gst::Object>("gst-display") else {
        return false;
    };
    da == db
}

/// Keyframes come when a viewer asks for one. This is the longest gap the
/// AV1 encoder allows between them.
const AV1_KEY_INT_MAX: u32 = 1024;

/// A quarter second of video bounds how far one frame (a keyframe, a scroll)
/// can burst over the average before the pacer has to queue it.
fn cpb_kbits(bitrate_kbps: u32) -> u32 {
    bitrate_kbps / 4
}

/// The fields past `data` feed the live benchmarks.
pub struct EncodedVideoPacket {
    pub data: Arc<[u8]>,
    #[cfg(test)]
    pub pts_ns: u64,
    #[cfg(test)]
    pub is_keyframe: bool,
    #[cfg(test)]
    pub encode_time: Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Backend {
    VaH264,
    VaAv1,
    VaVp9,
    OpenH264,
    Vp9Sw,
    Av1Sw,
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
    hardware: bool,
    cpu_caps: gst::Caps,
    active_caps: Mutex<Option<gst::Caps>>,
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

        let backend = match setting {
            Encoder::H264Gpu if encodes_on_gpu(Codec::H264) => Backend::VaH264,
            Encoder::H264Gpu | Encoder::H264Cpu => Backend::OpenH264,
            Encoder::Vp9 if encodes_on_gpu(Codec::Vp9) => Backend::VaVp9,
            Encoder::Vp9 => Backend::Vp9Sw,
            Encoder::Av1 if encodes_on_gpu(Codec::Av1) => Backend::VaAv1,
            Encoder::Av1 => Backend::Av1Sw,
        };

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

        let (encoder, implementation, hardware) = match backend {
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
                (enc, "VAAPI H264 (GStreamer)".to_owned(), true)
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
                (enc, "VAAPI AV1 (GStreamer)".to_owned(), true)
            }
            Backend::VaVp9 => {
                let enc = gst::ElementFactory::make("vavp9enc")
                    .name("vid_enc")
                    .property("bitrate", bitrate_kbps)
                    .property("key-int-max", fps * 10)
                    .property("target-usage", 7u32)
                    .build()
                    .context("create vavp9enc")?;
                (enc, "VAAPI VP9 (GStreamer)".to_owned(), true)
            }
            Backend::OpenH264 => {
                let enc = gst::ElementFactory::make("openh264enc")
                    .name("vid_enc")
                    .property("bitrate", bitrate_bps.min(u32::MAX as u64) as u32)
                    .property("gop-size", fps * 10)
                    .property_from_str("usage-type", "screen")
                    .property_from_str("rate-control", "bitrate")
                    .build()
                    .context("create openh264enc")?;
                (enc, "OpenH264 (GStreamer)".to_owned(), false)
            }
            Backend::Vp9Sw => {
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
                (enc, "libvpx VP9 (GStreamer)".to_owned(), false)
            }
            Backend::Av1Sw => {
                let enc = gst::ElementFactory::make("av1enc")
                    .name("vid_enc")
                    .property("target-bitrate", bitrate_kbps)
                    .property("cpu-used", 8u32)
                    .property("lag-in-frames", 0u32)
                    .property_from_str("usage-profile", "realtime")
                    .build()
                    .context("create av1enc")?;
                (enc, "libaom AV1 (GStreamer)".to_owned(), false)
            }
        };

        let appsink = gst_app::AppSink::builder()
            .name("vid_sink")
            .sync(false)
            .drop(false)
            .build();

        let mut chain: Vec<gst::Element> = vec![appsrc.clone().upcast()];
        if !hardware {
            chain.push(gst::ElementFactory::make("videoconvert").build()?);
        }
        chain.push(encoder.clone());

        match backend {
            Backend::VaH264 => {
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
            Backend::VaAv1 | Backend::Av1Sw => {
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
        let bound_va = if hardware { va_context.cloned() } else { None };
        if let Some(ctx) = &bound_va {
            pipeline.set_context(ctx);
        }

        pipeline
            .set_state(gst::State::Playing)
            .context("start video encoder pipeline")?;

        Ok(Self {
            pipeline,
            appsrc,
            appsink,
            encoder,
            va_context: bound_va,
            backend,
            hardware,
            cpu_caps: src_caps,
            active_caps: Mutex::new(None),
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
                if !self.hardware {
                    // Brief transition frame while capture switches from GPU to CPU output.
                    return Ok(None);
                }
                if !same_va_display(self.va_context.as_ref(), Some(va_context)) {
                    return Err(anyhow!("VA-API display context changed"));
                }
                let src_caps = sample
                    .caps()
                    .ok_or_else(|| anyhow!("GPU sample missing caps"))?;
                let mut caps = src_caps.to_owned();
                if let Some(structure) = caps.make_mut().structure_mut(0) {
                    structure.set("framerate", gst::Fraction::new(self.fps as i32, 1));
                }
                self.ensure_caps(&caps);
                let src_buf = sample
                    .buffer()
                    .ok_or_else(|| anyhow!("GPU sample missing buffer"))?;
                // Shallow copy: shares the underlying GstVaMemory (on the same
                // GstVaDisplay) with a fresh writable header for PTS.
                let buf = src_buf.copy();
                self.encode_buffer(buf).map(Some)
            }
            FrameData::Cpu(nv12) => self.encode_nv12(nv12).map(Some),
        }
    }

    pub fn encode_nv12(&self, nv12_bytes: &[u8]) -> Result<EncodedVideoPacket> {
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
            #[cfg(test)]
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

/// A decoded frame held directly in GPU video memory as zero-copy NV12 DMA-BUF
/// planes (with its `gst::Sample` keeping the fds alive), or in system memory NV12.
pub struct DecodedVideoFrame {
    pub sample: gst::Sample,
    pub width: u32,
    pub height: u32,
    pub colorimetry: Colorimetry,
    /// Media timestamp in nanoseconds (from the RTP 90 kHz clock), used by the
    /// stream surface presenter to smooth jitter bursts.
    pub pts_ns: Option<u64>,
    pub dmabuf: Option<DmaBufFrame>,
    pub decode_time: Duration,
}

/// GStreamer VA-API (with automatic software fallback) video decoder.
///
/// Decoded frames are pushed directly from `appsink`'s `new_sample` callback so
/// non-emitting packets (parameter sets, AV1 hidden frames, DPB reorder) never
/// stall the decode thread on a polling timeout.
pub struct VideoDecoder {
    pipeline: gst::Pipeline,
    appsrc: gst_app::AppSrc,
    implementation: String,
    hardware: bool,
    /// Maps pushed frame PTS (ns) -> push wallclock for accurate decode latency.
    in_flight: Arc<Mutex<VecDeque<(u64, Instant)>>>,
    /// `vp9parse` reads the frame size only from a keyframe. Fed a delta
    /// first, it announces caps without a size, `vavp9dec` refuses them, and
    /// the pipeline stops for good. So VP9 waits for its first keyframe.
    awaiting_keyframe: bool,
}

impl VideoDecoder {
    pub fn new(
        codec: Codec,
        on_frame: impl Fn(DecodedVideoFrame) + Send + Sync + 'static,
    ) -> Result<Self> {
        gst::init()?;

        let disable_vaapi = std::env::var_os("LK_DISABLE_VAAPI_DECODER").is_some();
        let disable_dmabuf = std::env::var_os("LK_VAAPI_NO_DMABUF").is_some();

        let (src_caps, parser_name, va_dec, sw_dec) = match codec {
            Codec::H264 => (
                gst::Caps::builder("video/x-h264")
                    .field("stream-format", "byte-stream")
                    .field("alignment", "au")
                    .build(),
                Some("h264parse"),
                "vah264dec",
                "avdec_h264",
            ),
            Codec::Av1 => (
                gst::Caps::builder("video/x-av1")
                    .field("stream-format", "obu-stream")
                    .field("alignment", "tu")
                    .build(),
                Some("av1parse"),
                "vaav1dec",
                "av1dec",
            ),
            Codec::Vp9 => (
                gst::Caps::builder("video/x-vp9").build(),
                Some("vp9parse"),
                "vavp9dec",
                "vp9dec",
            ),
            Codec::Vp8 => (
                gst::Caps::builder("video/x-vp8").build(),
                None,
                "vavp8dec",
                "vp8dec",
            ),
            other => return Err(anyhow!("unsupported decode codec: {other:?}")),
        };

        let use_va = !disable_vaapi && gst::ElementFactory::find(va_dec).is_some();
        let dec_name = if use_va { va_dec } else { sw_dec };
        let zero_copy_dmabuf = use_va && !disable_dmabuf;

        let pipeline = gst::Pipeline::new();
        let appsrc = gst_app::AppSrc::builder()
            .name("dec_src")
            .format(gst::Format::Time)
            .is_live(true)
            .do_timestamp(false)
            .build();
        appsrc.set_caps(Some(&src_caps));

        let decoder = gst::ElementFactory::make(dec_name)
            .name("vid_dec")
            .build()
            .with_context(|| format!("create {dec_name}"))?;
        if decoder.has_property("discard-corrupted-frames") {
            decoder.set_property("discard-corrupted-frames", true);
        }
        // Enable very-low-latency DPB bumping for Main/High profile WebRTC
        // H.264 streams without B-frames (`auto` only does this for Baseline).
        if decoder.has_property("compliance") {
            decoder.set_property_from_str("compliance", "flexible");
        }

        let sink_caps = if zero_copy_dmabuf {
            gst::Caps::builder("video/x-raw")
                .features([gst_alloc::CAPS_FEATURE_MEMORY_DMABUF])
                .field("format", "DMA_DRM")
                .build()
        } else {
            gst::Caps::builder("video/x-raw")
                .field("format", "NV12")
                .build()
        };

        let appsink = gst_app::AppSink::builder()
            .name("dec_sink")
            .caps(&sink_caps)
            .sync(false)
            .drop(false)
            .max_buffers(2)
            .build();

        if zero_copy_dmabuf && let Some(sink_pad) = appsink.static_pad("sink") {
            sink_pad.add_probe(gst::PadProbeType::QUERY_DOWNSTREAM, |_pad, info| {
                if let Some(gst::PadProbeData::Query(query)) = &mut info.data
                    && let gst::QueryViewMut::Allocation(alloc) = query.view_mut()
                {
                    alloc.add_allocation_meta::<gst_video::VideoMeta>(None);
                }
                gst::PadProbeReturn::Ok
            });
        }

        let in_flight: Arc<Mutex<VecDeque<(u64, Instant)>>> =
            Arc::new(Mutex::new(VecDeque::with_capacity(16)));
        let cb_in_flight = in_flight.clone();
        let last_emitted_pts = Mutex::new(None::<u64>);
        appsink.set_callbacks(
            gst_app::AppSinkCallbacks::builder()
                .new_sample(move |sink| {
                    let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                    let Some(decoded) = finish_decoded_sample(
                        sample,
                        zero_copy_dmabuf,
                        &cb_in_flight,
                        &last_emitted_pts,
                    ) else {
                        return Ok(gst::FlowSuccess::Ok);
                    };
                    on_frame(decoded);
                    Ok(gst::FlowSuccess::Ok)
                })
                .build(),
        );

        let mut chain: Vec<gst::Element> = vec![appsrc.clone().upcast()];
        if let Some(p_name) = parser_name {
            chain.push(
                gst::ElementFactory::make(p_name)
                    .build()
                    .with_context(|| format!("create {p_name}"))?,
            );
        }
        chain.push(decoder);
        if !use_va {
            // Software decoders may output I420; convert to NV12 so downstream is uniform.
            chain.push(gst::ElementFactory::make("videoconvert").build()?);
        }
        chain.push(appsink.upcast());

        let refs: Vec<&gst::Element> = chain.iter().collect();
        pipeline.add_many(&refs)?;
        gst::Element::link_many(&refs)?;

        pipeline
            .set_state(gst::State::Playing)
            .context("start video decoder pipeline")?;

        let implementation = if use_va {
            format!("VA-API ({dec_name})")
        } else {
            format!("{dec_name} (SW)")
        };

        Ok(Self {
            pipeline,
            appsrc,
            implementation,
            hardware: use_va,
            in_flight,
            awaiting_keyframe: codec == Codec::Vp9,
        })
    }

    pub fn implementation(&self) -> &str {
        &self.implementation
    }

    pub fn hardware(&self) -> bool {
        self.hardware
    }

    /// Feeds one encoded access unit into the decoder without blocking for output.
    pub fn push(&mut self, data: Arc<[u8]>, pts_ns: u64) -> Result<()> {
        if self.awaiting_keyframe {
            if !is_vp9_keyframe(&data) {
                return Ok(());
            }
            self.awaiting_keyframe = false;
        }
        // Wrap the Arc<[u8]> directly as read-only GstMemory (zero memcpy).
        let mut buf = gst::Buffer::from_slice(data);
        buf.get_mut()
            .unwrap()
            .set_pts(gst::ClockTime::from_nseconds(pts_ns));

        if let Ok(mut queue) = self.in_flight.lock() {
            if queue.len() >= 32 {
                queue.pop_front();
            }
            queue.push_back((pts_ns, Instant::now()));
        }

        self.appsrc
            .push_buffer(buf)
            .map_err(|e| anyhow!("decoder appsrc push_buffer: {e:?}"))?;
        Ok(())
    }
}

/// Drop frames that step backwards by less than this (stale/reordered frames),
/// while still allowing a full clock reset after a sender restart or wraparound.
const ROLLBACK_WINDOW_NS: u64 = 2_000_000_000;

fn finish_decoded_sample(
    sample: gst::Sample,
    zero_copy_dmabuf: bool,
    in_flight: &Mutex<VecDeque<(u64, Instant)>>,
    last_emitted_pts: &Mutex<Option<u64>>,
) -> Option<DecodedVideoFrame> {
    let sample_pts = sample
        .buffer()
        .and_then(|b| b.pts())
        .map(gst::ClockTime::nseconds);
    if let (Some(pts), Ok(mut prev)) = (sample_pts, last_emitted_pts.lock()) {
        if let Some(last) = *prev
            && pts < last
            && last - pts < ROLLBACK_WINDOW_NS
        {
            return None;
        }
        *prev = Some(pts);
    }
    let decode_time = in_flight
        .lock()
        .ok()
        .and_then(|mut queue| {
            if let Some(pts) = sample_pts {
                while let Some(&(queued_pts, pushed_at)) = queue.front() {
                    queue.pop_front();
                    if queued_pts == pts {
                        return Some(pushed_at.elapsed());
                    }
                    if queued_pts > pts {
                        // Out-of-order PTS; put back and fall back to zero.
                        queue.push_front((queued_pts, pushed_at));
                        break;
                    }
                }
                None
            } else {
                queue.pop_front().map(|(_, pushed_at)| pushed_at.elapsed())
            }
        })
        .unwrap_or_default();

    let caps = sample.caps()?;
    let structure = caps.structure(0)?;
    let width = structure.get::<i32>("width").ok()? as u32;
    let height = structure.get::<i32>("height").ok()? as u32;
    let colorimetry = parse_colorimetry(structure, height);

    let dmabuf = if zero_copy_dmabuf {
        extract_dmabuf_frame(&sample, structure, width, height)
    } else {
        None
    };

    Some(DecodedVideoFrame {
        sample,
        width,
        height,
        colorimetry,
        pts_ns: sample_pts,
        dmabuf,
        decode_time,
    })
}

fn parse_colorimetry(structure: &gst::StructureRef, height: u32) -> Colorimetry {
    let default = Colorimetry::default_for_height(height);
    let Ok(raw) = structure.get::<&str>("colorimetry") else {
        return default;
    };
    let Ok(parsed) = gst_video::VideoColorimetry::from_str(raw) else {
        return default;
    };
    let matrix = match parsed.matrix() {
        gst_video::VideoColorMatrix::Bt709 => ColorMatrix::Bt709,
        gst_video::VideoColorMatrix::Bt601
        | gst_video::VideoColorMatrix::Fcc
        | gst_video::VideoColorMatrix::Smpte240m => ColorMatrix::Bt601,
        _ => default.matrix,
    };
    let full_range = match parsed.range() {
        gst_video::VideoColorRange::Range0_255 => true,
        gst_video::VideoColorRange::Range16_235 => false,
        _ => default.full_range,
    };
    Colorimetry { matrix, full_range }
}

impl Drop for VideoDecoder {
    fn drop(&mut self) {
        let _ = self.pipeline.set_state(gst::State::Null);
    }
}

/// Whether an encoded access unit carries a random-access keyframe for `codec`.
pub fn is_keyframe(codec: Codec, data: &[u8]) -> bool {
    match codec {
        Codec::H264 => is_h264_keyframe(data),
        Codec::Av1 => is_av1_keyframe(data),
        Codec::Vp9 => is_vp9_keyframe(data),
        Codec::Vp8 => data.first().is_some_and(|&byte| byte & 0x01 == 0),
        _ => false,
    }
}

fn is_h264_keyframe(data: &[u8]) -> bool {
    let mut i = 0;
    while i + 3 < data.len() {
        let start_len = if data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 {
            3
        } else if i + 4 < data.len()
            && data[i] == 0
            && data[i + 1] == 0
            && data[i + 2] == 0
            && data[i + 3] == 1
        {
            4
        } else {
            i += 1;
            continue;
        };
        let nal_idx = i + start_len;
        if nal_idx < data.len() && (data[nal_idx] & 0x1F) == 5 {
            return true;
        }
        i = nal_idx;
    }
    false
}

/// An AV1 random-access temporal unit opens with a Sequence Header OBU (type 1),
/// optionally preceded by a Temporal Delimiter OBU (type 2).
fn is_av1_keyframe(data: &[u8]) -> bool {
    let mut i = 0;
    while i < data.len() {
        let header = data[i];
        let obu_type = (header >> 3) & 0x0F;
        if obu_type == 1 {
            return true;
        }
        if obu_type == 6 || obu_type == 3 {
            // Reached a frame without seeing a sequence header.
            return false;
        }
        let has_extension = header & 0x04 != 0;
        let has_size = header & 0x02 != 0;
        let header_end = i + 1 + usize::from(has_extension);
        if !has_size || header_end > data.len() {
            return false;
        }
        let mut size = 0usize;
        let mut leb_len = 0usize;
        for (k, &byte) in data[header_end..].iter().take(5).enumerate() {
            size |= usize::from(byte & 0x7F) << (7 * k);
            leb_len = k + 1;
            if byte & 0x80 == 0 {
                break;
            }
        }
        let Some(next) = header_end
            .checked_add(leb_len)
            .and_then(|p| p.checked_add(size))
        else {
            return false;
        };
        if next <= i || next > data.len() {
            return false;
        }
        i = next;
    }
    false
}

/// Reads `frame_type` from a VP9 uncompressed header (VP9 spec 6.2), which
/// starts with frame_marker(2), profile_low(1), profile_high(1), a reserved
/// bit for profile 3, show_existing_frame(1), then frame_type(1), 0 for a key.
fn is_vp9_keyframe(frame: &[u8]) -> bool {
    let Some(&byte) = frame.first() else {
        return false;
    };
    if byte >> 6 != 0b10 {
        return false;
    }
    let profile = ((byte >> 5) & 1) | (((byte >> 4) & 1) << 1);
    let show_existing_frame_bit = if profile == 3 { 2 } else { 3 };
    let show_existing_frame = (byte >> show_existing_frame_bit) & 1;
    let frame_type = (byte >> (show_existing_frame_bit - 1)) & 1;
    show_existing_frame == 0 && frame_type == 0
}

fn extract_dmabuf_frame(
    sample: &gst::Sample,
    structure: &gst::StructureRef,
    width: u32,
    height: u32,
) -> Option<DmaBufFrame> {
    let buf = sample.buffer()?;
    let n_mem = buf.n_memory();
    if n_mem == 0 {
        return None;
    }

    let modifier = structure
        .get::<&str>("drm-format")
        .ok()
        .and_then(|fmt| {
            let (_, mod_str) = fmt.split_once(':')?;
            let hex = mod_str
                .strip_prefix("0x")
                .or_else(|| mod_str.strip_prefix("0X"))
                .unwrap_or(mod_str);
            u64::from_str_radix(hex, 16).ok()
        })
        .unwrap_or(0);

    let meta = buf.meta::<gst_video::VideoMeta>();
    let (off0, off1, stride0, stride1) = if let Some(meta) = meta {
        let offsets = meta.offset();
        let strides = meta.stride();
        if offsets.len() < 2 || strides.len() < 2 {
            return None;
        }
        (
            offsets[0] as u32,
            offsets[1] as u32,
            strides[0] as u32,
            strides[1] as u32,
        )
    } else {
        (0, width * height, width, width)
    };

    let mem0 = buf.peek_memory(0);
    let dmabuf0 = mem0.downcast_memory_ref::<gst_alloc::DmaBufMemory>()?;
    let fd0 = dmabuf0.fd();
    let base_off0 = mem0.offset() as u32;

    let (fd1, base_off1, plane1_off) = if n_mem >= 2 {
        let mem1 = buf.peek_memory(1);
        let dmabuf1 = mem1.downcast_memory_ref::<gst_alloc::DmaBufMemory>()?;
        let mem0_size = mem0.size() as u32;
        let rel = off1.saturating_sub(mem0_size);
        (dmabuf1.fd(), mem1.offset() as u32, rel)
    } else {
        (fd0, base_off0, off1)
    };

    Some(DmaBufFrame {
        width: width as i32,
        height: height as i32,
        planes: [
            DmaBufPlane {
                fd: fd0,
                offset: base_off0 + off0,
                pitch: stride0,
                modifier,
            },
            DmaBufPlane {
                fd: fd1,
                offset: base_off1 + plane1_off,
                pitch: stride1,
                modifier,
            },
        ],
    })
}

#[cfg(test)]
mod tests {
    use str0m::format::Codec;

    use super::is_keyframe;

    #[test]
    fn keyframes_are_detected_across_codecs() {
        // H.264 SPS + IDR vs non-IDR slice.
        assert!(is_keyframe(
            Codec::H264,
            &[0, 0, 0, 1, 0x67, 0x42, 0, 0, 0, 1, 0x65, 0x88]
        ));
        assert!(!is_keyframe(Codec::H264, &[0, 0, 0, 1, 0x41, 0x9a]));
        // AV1 TD + Sequence Header vs Frame OBU alone.
        assert!(is_keyframe(Codec::Av1, &[0x12, 0x00, 0x0a, 0x02, 1, 2]));
        assert!(!is_keyframe(Codec::Av1, &[0x12, 0x00, 0x32, 0x02, 1, 2]));
        // VP9 profile 0 & 3 keyframes vs deltas, show_existing_frame, garbage.
        assert!(is_keyframe(Codec::Vp9, &[0b1000_0010]));
        assert!(!is_keyframe(Codec::Vp9, &[0b1000_0110]));
        assert!(is_keyframe(Codec::Vp9, &[0b1011_0001]));
        assert!(!is_keyframe(Codec::Vp9, &[0b1011_0011]));
        assert!(!is_keyframe(Codec::Vp9, &[0b1000_1000]));
        assert!(!is_keyframe(Codec::Vp9, &[]));
        // VP8 bit 0 == 0 is keyframe.
        assert!(is_keyframe(Codec::Vp8, &[0x10, 0x00]));
        assert!(!is_keyframe(Codec::Vp8, &[0x11, 0x00]));
    }
}
