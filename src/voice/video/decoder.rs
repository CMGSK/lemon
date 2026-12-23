use std::collections::VecDeque;
use std::str::FromStr as _;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_allocators as gst_alloc;
use gstreamer_app as gst_app;
use gstreamer_video as gst_video;
use str0m::format::Codec;

use super::dmabuf::{extract_dmabuf_frame, parse_drm_modifier};
use super::keyframe::is_vp9_keyframe;
use crate::voice::types::{ColorMatrix, Colorimetry, DmaBufFrame};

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

#[derive(Clone, Copy)]
struct Submission {
    pts: u64,
    pushed: Instant,
    received: Instant,
}

/// Cached immutable metadata parsed from the latest `gst::Caps` pointer so we
/// don't re-parse strings (`colorimetry`, `drm-format`) 60 times a second.
#[derive(Clone, Copy)]
struct CachedCaps {
    ptr: usize,
    width: u32,
    height: u32,
    colorimetry: Colorimetry,
    modifier: Option<u64>,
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
    in_flight: Arc<Mutex<VecDeque<Submission>>>,
    /// `vp9parse` reads the frame size only from a keyframe. Fed a delta
    /// first, it announces caps without a size, `vavp9dec` refuses them, and
    /// the pipeline stops for good. So VP9 waits for its first keyframe.
    awaiting_keyframe: bool,
}

impl VideoDecoder {
    #[cfg(test)]
    pub fn new(
        codec: Codec,
        on_frame: impl Fn(DecodedVideoFrame) + Send + Sync + 'static,
    ) -> Result<Self> {
        Self::open(codec, false, on_frame)
    }

    pub fn open(
        codec: Codec,
        software: bool,
        on_frame: impl Fn(DecodedVideoFrame) + Send + Sync + 'static,
    ) -> Result<Self> {
        let cb = Arc::new(on_frame);
        let first = cb.clone();
        let result = Self::build(codec, software, move |f| first(f));
        match result {
            Err(error) if !software => {
                tracing::warn!("voice: decoder setup failed ({error}), retrying with software");
                Self::build(codec, true, move |f| cb(f))
            }
            result => result,
        }
    }

    fn build(
        codec: Codec,
        software: bool,
        on_frame: impl Fn(DecodedVideoFrame) + Send + Sync + 'static,
    ) -> Result<Self> {
        gst::init()?;

        let disable_nvdec = software || std::env::var_os("LK_DISABLE_NVDEC").is_some();
        let disable_vaapi = software || std::env::var_os("LK_DISABLE_VAAPI_DECODER").is_some();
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
        if !hardware {
            // Cap software decoder threads conservatively so fallback never
            // fights demanding games for every core, and keep H.264 on slice
            // threading so FFmpeg doesn't buffer N frames (>250 ms at 30 fps).
            let threads = std::thread::available_parallelism()
                .map(|n| n.get().clamp(2, 4))
                .unwrap_or(2);
            if decoder.has_property("thread-type") {
                decoder.set_property_from_str("thread-type", "slice");
            }
            if decoder.has_property("max-threads") {
                decoder.set_property("max-threads", threads as i32);
            } else if decoder.has_property("n-threads") {
                decoder.set_property("n-threads", threads as u32);
            } else if decoder.has_property("threads") {
                decoder.set_property("threads", threads as u32);
            }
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

        let in_flight: Arc<Mutex<VecDeque<Submission>>> =
            Arc::new(Mutex::new(VecDeque::with_capacity(16)));
        let cb_in_flight = in_flight.clone();
        let last_emitted_pts = Mutex::new(None::<u64>);
        let cached_caps = Mutex::new(None::<CachedCaps>);
        appsink.set_callbacks(
            gst_app::AppSinkCallbacks::builder()
                .new_sample(move |sink| {
                    let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                    let Some(decoded) = finish_decoded_sample(
                        sample,
                        zero_copy_dmabuf,
                        &cb_in_flight,
                        &last_emitted_pts,
                        &cached_caps,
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
            // Software decoders may output I420; convert to NV12 with 2 threads
            // so high-res software fallback stays under budget without starving games.
            let conv = gst::ElementFactory::make("videoconvert").build()?;
            if conv.has_property("n-threads") {
                conv.set_property("n-threads", 2u32);
            }
            chain.push(conv);
        }
        chain.push(appsink.upcast());

        let refs: Vec<&gst::Element> = chain.iter().collect();
        pipeline.add_many(&refs)?;
        gst::Element::link_many(&refs)?;

        pipeline
            .set_state(gst::State::Playing)
            .inspect_err(|_| {
                let _ = pipeline.set_state(gst::State::Null);
            })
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

    pub fn failed(&self) -> bool {
        self.pipeline
            .bus()
            .and_then(|b| b.pop_filtered(&[gst::MessageType::Error, gst::MessageType::Eos]))
            .is_some()
    }

    /// Feeds one encoded access unit into the decoder without blocking for output.
    #[cfg(test)]
    pub fn push(&mut self, data: impl AsRef<[u8]> + Send + 'static, pts_ns: u64) -> Result<()> {
        self.push_received(data, pts_ns, Instant::now())
    }

    pub fn push_received(
        &mut self,
        data: impl AsRef<[u8]> + Send + 'static,
        pts_ns: u64,
        received: Instant,
    ) -> Result<()> {
        let bytes = data.as_ref();
        if self.appsrc.current_level_buffers() >= 48
            || self.appsrc.current_level_bytes() + bytes.len() as u64 > 16 * 1024 * 1024
        {
            anyhow::bail!("decoder input backlog");
        }
        if self.awaiting_keyframe {
            if !is_vp9_keyframe(bytes) {
                return Ok(());
            }
            self.awaiting_keyframe = false;
        }
        // Wrap the owned buffer directly as read-only GstMemory (zero memcpy).
        // Mark complete AU/TU boundaries with `MARKER` so `h264parse` and
        // `av1parse` flush immediately instead of waiting for the next packet.
        let mut buf = gst::Buffer::from_slice(data);
        {
            let buf_mut = buf.get_mut().unwrap();
            buf_mut.set_pts(gst::ClockTime::from_nseconds(pts_ns));
            buf_mut.set_flags(gst::BufferFlags::MARKER);
        }

        if let Ok(mut queue) = self.in_flight.lock() {
            if queue.len() >= 48 {
                anyhow::bail!("decoder output backlog");
            }
            queue.push_back(Submission {
                pts: pts_ns,
                pushed: Instant::now(),
                received,
            });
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
    in_flight: &Mutex<VecDeque<Submission>>,
    last_emitted_pts: &Mutex<Option<u64>>,
    cached_caps: &Mutex<Option<CachedCaps>>,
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
    let submission = in_flight.lock().ok().and_then(|mut queue| {
        if let Some(pts) = sample_pts {
            while queue.front().is_some_and(|s| s.pts < pts) {
                queue.pop_front();
            }
            if queue.front()?.pts != pts {
                return None;
            }
        }
        queue.pop_front()
    });
    let age = submission.map(|s| s.received.elapsed()).unwrap_or_default();
    let remaining = Duration::from_millis(250).checked_sub(age)?;

    let caps = sample.caps()?;
    let caps_ptr = caps.as_ptr() as usize;
    let parsed = {
        let mut guard = cached_caps.lock().ok();
        if let Some(cached) = guard.as_deref().copied().flatten()
            && cached.ptr == caps_ptr
        {
            cached
        } else {
            let structure = caps.structure(0)?;
            let width = u32::try_from(structure.get::<i32>("width").ok()?).ok()?;
            let height = u32::try_from(structure.get::<i32>("height").ok()?).ok()?;
            if width == 0 || height == 0 {
                return None;
            }
            let next = CachedCaps {
                ptr: caps_ptr,
                width,
                height,
                colorimetry: parse_colorimetry(structure, height),
                modifier: zero_copy_dmabuf
                    .then(|| parse_drm_modifier(structure))
                    .flatten(),
            };
            if let Some(slot) = guard.as_deref_mut() {
                *slot = Some(next);
            }
            next
        }
    };

    let dmabuf = parsed
        .modifier
        .and_then(|modifier| extract_dmabuf_frame(&sample, modifier, parsed.width, parsed.height));

    if let Some(frame) = &dmabuf
        && !frame.wait_readable(remaining)
    {
        return None;
    }

    Some(DecodedVideoFrame {
        sample,
        width: parsed.width,
        height: parsed.height,
        colorimetry: parsed.colorimetry,
        pts_ns: sample_pts,
        dmabuf,
        decode_time: submission.map(|s| s.pushed.elapsed()).unwrap_or_default(),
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
