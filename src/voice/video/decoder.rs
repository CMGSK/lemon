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

use super::keyframe::is_vp9_keyframe;
use crate::voice::types::{ColorMatrix, Colorimetry, DmaBufFrame, DmaBufPlane};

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
                eprintln!("voice: decoder setup failed ({error}), retrying with software");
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
    pub fn push(&mut self, data: Arc<[u8]>, pts_ns: u64) -> Result<()> {
        self.push_received(data, pts_ns, Instant::now())
    }

    pub fn push_received(&mut self, data: Arc<[u8]>, pts_ns: u64, received: Instant) -> Result<()> {
        if self.appsrc.current_level_buffers() >= 48
            || self.appsrc.current_level_bytes() + data.len() as u64 > 16 * 1024 * 1024
        {
            anyhow::bail!("decoder input backlog");
        }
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
    if submission.is_some_and(|s| s.received.elapsed() > Duration::from_millis(250)) {
        return None;
    }
    let decode_time = submission.map(|s| s.pushed.elapsed()).unwrap_or_default();

    let caps = sample.caps()?;
    let structure = caps.structure(0)?;
    let width = u32::try_from(structure.get::<i32>("width").ok()?).ok()?;
    let height = u32::try_from(structure.get::<i32>("height").ok()?).ok()?;
    if width == 0 || height == 0 {
        return None;
    }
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

fn extract_dmabuf_frame(
    sample: &gst::Sample,
    structure: &gst::StructureRef,
    width: u32,
    height: u32,
) -> Option<DmaBufFrame> {
    let buf = sample.buffer()?;
    let modifier = match structure.get::<&str>("drm-format").ok() {
        Some("NV12") | None => 0,
        Some(fmt) => {
            let hex = fmt.strip_prefix("NV12:")?;
            u64::from_str_radix(hex.trim_start_matches("0x"), 16).ok()?
        }
    };
    // Plane offsets are buffer-relative, even when the planes use different
    // descriptors. Reject negative strides and spans crossing a memory block.
    let meta = buf.meta::<gst_video::VideoMeta>()?;
    let plane = |index: usize, row_bytes: u32, rows: u32| -> Option<DmaBufPlane> {
        let start = *meta.offset().get(index)?;
        let pitch = u32::try_from(*meta.stride().get(index)?).ok()?;
        let size = plane_size(pitch, row_bytes, rows)?;
        let (blocks, skip) = buf.find_memory(start..start.checked_add(size)?)?;
        if blocks.len() != 1 {
            return None;
        }
        let memory = buf.peek_memory(blocks.start);
        let fd = memory
            .downcast_memory_ref::<gst_alloc::DmaBufMemory>()?
            .fd();
        Some(DmaBufPlane {
            fd,
            offset: u32::try_from(memory.offset().checked_add(skip)?).ok()?,
            pitch,
            modifier,
        })
    };
    Some(DmaBufFrame {
        width: i32::try_from(width).ok()?,
        height: i32::try_from(height).ok()?,
        planes: [
            plane(0, width, height)?,
            plane(1, width.next_multiple_of(2), height.div_ceil(2))?,
        ],
    })
}

fn plane_size(pitch: u32, row_bytes: u32, rows: u32) -> Option<usize> {
    if pitch < row_bytes || row_bytes == 0 {
        return None;
    }
    let span = pitch
        .checked_mul(rows.checked_sub(1)?)?
        .checked_add(row_bytes)?;
    Some(span as usize)
}

#[test]
fn rejects_bad_plane_layouts() {
    assert_eq!(plane_size(8, 6, 3), Some(22));
    assert_eq!(plane_size(3, 4, 3), None);
    assert_eq!(plane_size(8, 6, 0), None);
    assert_eq!(plane_size(u32::MAX, 6, 2), None);
}
