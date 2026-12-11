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

fn va_encoder_factory(codec: Codec) -> Option<&'static str> {
    if std::env::var_os("LK_DISABLE_VAAPI_ENCODER").is_some() || gst::init().is_err() {
        return None;
    }
    let factory = match codec {
        Codec::H264 => "vah264enc",
        Codec::Av1 => "vaav1enc",
        Codec::Vp9 => "vavp9enc",
        _ => return None,
    };
    gst::ElementFactory::find(factory).map(|_| factory)
}

fn nv_encoder_factory(codec: Codec) -> Option<&'static str> {
    if std::env::var_os("LK_DISABLE_NVENC").is_some() || gst::init().is_err() {
        return None;
    }
    let candidates: &[&str] = match codec {
        Codec::H264 => &["nvh264enc", "nvautogpuh264enc"],
        Codec::Av1 => &["nvav1enc", "nvautogpuav1enc"],
        _ => return None,
    };
    candidates
        .iter()
        .copied()
        .find(|name| gst::ElementFactory::find(name).is_some())
}

/// Whether `setting` will run on a VA-API hardware encoder (and can therefore
/// ingest zero-copy NV12 `memory:VAMemory` frames straight from `vapostproc`).
pub fn will_encode_on_gpu(setting: Encoder) -> bool {
    match setting {
        Encoder::H264Gpu => va_encoder_factory(Codec::H264).is_some(),
        Encoder::Vp9 => va_encoder_factory(Codec::Vp9).is_some(),
        Encoder::Av1 => va_encoder_factory(Codec::Av1).is_some(),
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
    NvH264(&'static str),
    NvAv1(&'static str),
    OpenH264,
    Vp9Sw,
    Av1Sw,
}

impl Backend {
    fn is_vaapi(self) -> bool {
        matches!(self, Self::VaH264 | Self::VaAv1 | Self::VaVp9)
    }

    fn is_software(self) -> bool {
        matches!(self, Self::OpenH264 | Self::Vp9Sw | Self::Av1Sw)
    }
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
    if enc.has_property("b-frames") {
        enc.set_property_from_str("b-frames", "0");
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
            Encoder::H264Gpu => {
                if va_encoder_factory(Codec::H264).is_some() {
                    Backend::VaH264
                } else if let Some(nv) = nv_encoder_factory(Codec::H264) {
                    Backend::NvH264(nv)
                } else {
                    Backend::OpenH264
                }
            }
            Encoder::H264Cpu => Backend::OpenH264,
            Encoder::Vp9 if va_encoder_factory(Codec::Vp9).is_some() => Backend::VaVp9,
            Encoder::Vp9 => Backend::Vp9Sw,
            Encoder::Av1 => {
                if va_encoder_factory(Codec::Av1).is_some() {
                    Backend::VaAv1
                } else if let Some(nv) = nv_encoder_factory(Codec::Av1) {
                    Backend::NvAv1(nv)
                } else {
                    Backend::Av1Sw
                }
            }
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
                (enc, "libvpx VP9 (GStreamer)".to_owned())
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
            .context("start video encoder pipeline")?;

        Ok(Self {
            pipeline,
            appsrc,
            appsink,
            encoder,
            va_context: bound_va,
            backend,
            hardware: backend.is_vaapi(),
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

        let disable_nvdec = std::env::var_os("LK_DISABLE_NVDEC").is_some();
        let disable_vaapi = std::env::var_os("LK_DISABLE_VAAPI_DECODER").is_some();
        let disable_dmabuf = std::env::var_os("LK_VAAPI_NO_DMABUF").is_some();

        let (src_caps, parser_name, nv_dec, va_dec, sw_dec) = match codec {
            Codec::H264 => (
                gst::Caps::builder("video/x-h264")
                    .field("stream-format", "byte-stream")
                    .field("alignment", "au")
                    .build(),
                Some("h264parse"),
                "nvh264dec",
                "vah264dec",
                "avdec_h264",
            ),
            Codec::Av1 => (
                gst::Caps::builder("video/x-av1")
                    .field("stream-format", "obu-stream")
                    .field("alignment", "tu")
                    .build(),
                Some("av1parse"),
                "nvav1dec",
                "vaav1dec",
                "av1dec",
            ),
            Codec::Vp9 => (
                gst::Caps::builder("video/x-vp9").build(),
                Some("vp9parse"),
                "nvvp9dec",
                "vavp9dec",
                "vp9dec",
            ),
            Codec::Vp8 => (
                gst::Caps::builder("video/x-vp8").build(),
                None,
                "nvvp8dec",
                "vavp8dec",
                "vp8dec",
            ),
            other => return Err(anyhow!("unsupported decode codec: {other:?}")),
        };

        #[derive(Clone, Copy, PartialEq, Eq)]
        enum DecBackend {
            Nvdec,
            Vaapi,
            Software,
        }

        // Prefer native NVDEC over VA-API so NVIDIA machines with
        // `nvidia-vaapi-driver` installed use NVDEC directly.
        let (dec_backend, dec_name) =
            if !disable_nvdec && gst::ElementFactory::find(nv_dec).is_some() {
                (DecBackend::Nvdec, nv_dec)
            } else if !disable_vaapi && gst::ElementFactory::find(va_dec).is_some() {
                (DecBackend::Vaapi, va_dec)
            } else {
                (DecBackend::Software, sw_dec)
            };
        let hardware = dec_backend != DecBackend::Software;
        let zero_copy_dmabuf = dec_backend == DecBackend::Vaapi && !disable_dmabuf;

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

        let nv12_caps = gst::Caps::builder("video/x-raw")
            .field("format", "NV12")
            .build();
        let sink_caps = if zero_copy_dmabuf {
            // Prefer zero-copy DMA-BUF on VA-API, falling back to NV12 if a
            // VA-API driver cannot export `DMA_DRM`.
            let mut caps = gst::Caps::builder("video/x-raw")
                .features([gst_alloc::CAPS_FEATURE_MEMORY_DMABUF])
                .field("format", "DMA_DRM")
                .build();
            caps.merge(nv12_caps);
            caps
        } else {
            nv12_caps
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
        if !hardware {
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

        let implementation = match dec_backend {
            DecBackend::Nvdec => format!("NVDEC ({dec_name})"),
            DecBackend::Vaapi => format!("VA-API ({dec_name})"),
            DecBackend::Software => format!("{dec_name} (SW)"),
        };

        Ok(Self {
            pipeline,
            appsrc,
            implementation,
            hardware,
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

    /// Run on an NVIDIA Linux machine to verify NVENC + NVDEC end-to-end:
    /// ```
    /// cargo test -- --ignored --nocapture voice::video::tests::nvcodec
    /// ```
    #[test]
    #[ignore = "needs NVIDIA NVENC/NVDEC"]
    fn nvcodec_encodes_and_decodes_on_nvidia() {
        use std::sync::mpsc;
        use std::time::Duration;

        use super::{VideoDecoder, VideoEncoder, nv_encoder_factory};
        use crate::voice::Nv12Frame;
        use crate::voice::share_settings::Encoder;

        gstreamer::init().unwrap();
        assert!(
            nv_encoder_factory(Codec::H264).is_some(),
            "nvh264enc not found — check that NVIDIA driver + libcuda.so.1 are visible to GStreamer"
        );
        assert!(
            gstreamer::ElementFactory::find("nvh264dec").is_some(),
            "nvh264dec not found — check gst-plugins-bad nvcodec + libcuda.so.1"
        );

        let (width, height, fps) = (1280u32, 720u32, 60u32);
        let y_len = (width * height) as usize;
        let uv_len = (width * height / 2) as usize;
        let mut nv12 = vec![200u8; y_len + uv_len];
        for pair in nv12[y_len..].as_chunks_mut::<2>().0 {
            pair[0] = 90;
            pair[1] = 180;
        }

        let mut cases = vec![(Encoder::H264Gpu, Codec::H264)];
        if nv_encoder_factory(Codec::Av1).is_some()
            && gstreamer::ElementFactory::find("nvav1dec").is_some()
        {
            cases.push((Encoder::Av1, Codec::Av1));
        } else {
            eprintln!("nvcodec: skipping AV1 (nvav1enc/nvav1dec require RTX 40/50 series)");
        }

        for (setting, codec) in cases {
            let enc = VideoEncoder::new(setting, width, height, fps, 4_000_000)
                .expect("start NVENC encoder");
            assert!(
                enc.implementation().starts_with("NVENC "),
                "expected NVENC, got {}",
                enc.implementation()
            );

            let (tx, rx) = mpsc::channel();
            let mut dec = VideoDecoder::new(codec, move |frame| {
                let _ = tx.send(frame);
            })
            .expect("start NVDEC decoder");
            assert!(dec.hardware(), "expected hardware NVDEC decoder");
            assert!(
                dec.implementation().starts_with("NVDEC "),
                "expected NVDEC, got {}",
                dec.implementation()
            );

            let mut encode_total = Duration::ZERO;
            let mut decode_total = Duration::ZERO;
            let mut decoded_count = 0usize;
            for i in 0..20u64 {
                if i == 5 {
                    enc.set_bitrate(1_500_000);
                }
                if i == 10 {
                    enc.force_keyframe();
                }
                if i == 15 {
                    enc.set_bitrate(4_000_000);
                }
                let pkt = enc.encode_nv12(&nv12).expect("NVENC encode frame");
                assert!(!pkt.data.is_empty(), "{codec:?} empty packet at frame {i}");
                if i == 0 || i == 10 {
                    assert!(
                        is_keyframe(codec, &pkt.data),
                        "{codec:?} frame {i} was not a keyframe"
                    );
                }
                encode_total += pkt.encode_time;
                dec.push(pkt.data, pkt.pts_ns).expect("NVDEC push packet");
            }

            for _ in 0..20 {
                match rx.recv_timeout(Duration::from_secs(2)) {
                    Ok(frame) => {
                        assert_eq!((frame.width, frame.height), (width, height));
                        decode_total += frame.decode_time;
                        let nv = Nv12Frame::from_decoded(frame);
                        let [(y, stride_y), _] = nv.planes();
                        let center_y = y[(height / 2 * stride_y + width / 2) as usize];
                        assert!(
                            (180..=220).contains(&center_y),
                            "{codec:?} unexpected decoded luma {center_y} (expected ~200)"
                        );
                        decoded_count += 1;
                    }
                    Err(_) => break,
                }
            }
            assert!(
                decoded_count >= 18,
                "{codec:?}: only decoded {decoded_count}/20 frames"
            );
            eprintln!(
                "{} -> {}: {decoded_count}/20 frames, avg encode {:.2} ms, avg decode {:.2} ms",
                enc.implementation(),
                dec.implementation(),
                encode_total.as_secs_f64() * 1000.0 / 20.0,
                decode_total.as_secs_f64() * 1000.0 / decoded_count as f64,
            );
        }
    }

    #[test]
    #[ignore = "prints local GStreamer/GPU/DMA-BUF/decoder-teardown diagnostics"]
    fn nvidia_diagnostics() {
        use super::*;
        use std::sync::mpsc;

        gst::init().unwrap();
        let (maj, min, mic, nano) = gst::version();
        eprintln!("GStreamer: {maj}.{min}.{mic}.{nano}");

        let elements = [
            "nvh264enc",
            "nvautogpuh264enc",
            "nvav1enc",
            "nvautogpuav1enc",
            "nvh264dec",
            "nvav1dec",
            "nvvp9dec",
            "nvvp8dec",
            "vapostproc",
            "vah264enc",
            "vaav1enc",
            "vah264dec",
            "glupload",
            "glcolorscale",
            "glcolorconvert",
            "gldownload",
            "videocrop",
            "videoscale",
        ];
        let present: Vec<&str> = elements
            .into_iter()
            .filter(|name| gst::ElementFactory::find(name).is_some())
            .collect();
        eprintln!("GStreamer elements present: {present:?}");
        eprintln!(
            "will_encode_on_gpu: H264Gpu={}, Av1={}",
            will_encode_on_gpu(Encoder::H264Gpu),
            will_encode_on_gpu(Encoder::Av1),
        );

        #[cfg(target_os = "linux")]
        eprint!(
            "GPU capture probe:\n{}",
            crate::voice::screen_capture::gpu_debug_probe()
        );

        // Exercise rapid open -> decode -> drop cycles on H.264 to check for
        // teardown crashes in NVDEC/VA-API `set_state(Null)`.
        let (w, h) = (640u32, 360u32);
        let mut nv12 = vec![180u8; (w * h) as usize];
        nv12.resize((w * h * 3 / 2) as usize, 128);
        let enc =
            VideoEncoder::new(Encoder::H264Gpu, w, h, 30, 2_000_000).expect("open H.264 encoder");
        eprintln!("H.264 encoder: {}", enc.implementation());
        for cycle in 0..3 {
            let (tx, rx) = mpsc::channel();
            let mut dec = VideoDecoder::new(Codec::H264, move |frame| {
                let _ = tx.send(frame);
            })
            .expect("open H.264 decoder");
            if cycle == 0 {
                eprintln!(
                    "H.264 decoder: {} (hw={})",
                    dec.implementation(),
                    dec.hardware()
                );
            }
            enc.force_keyframe();
            for _ in 0..10 {
                let pkt = enc.encode_nv12(&nv12).expect("encode");
                dec.push(pkt.data, pkt.pts_ns).expect("push");
            }
            let first = rx
                .recv_timeout(Duration::from_secs(2))
                .expect("decoded at least one frame");
            let _ = crate::voice::Nv12Frame::from_decoded(first);
            drop(dec);
        }
        eprintln!("3x H.264 decoder open/decode/drop cycles succeeded");
    }
}
