//! Captured DMA-BUFs converted to NV12 and scaled on the GPU via GStreamer
//! `vapostproc`.

use std::os::fd::{BorrowedFd, IntoRawFd, RawFd};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_allocators as gst_alloc;
use gstreamer_allocators::DmaBufAllocatorExtManual as _;
use gstreamer_app as gst_app;
use gstreamer_video as gst_video;

use super::cpu::{CapturedFrame, FrameData, PixelFormat};
use crate::voice::share_settings::Resolution;

/// A captured frame in one plane of a DMA-BUF, valid while the capturer
/// holds the buffer.
pub struct DmaBufImage {
    pub fd: RawFd,
    pub offset: u32,
    pub stride: u32,
    pub width: u32,
    pub height: u32,
    /// The part of the frame that shows the screen.
    pub visible: Region,
    pub format: PixelFormat,
    pub modifier: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Region {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// Whether the GPU converts captured DMA-BUF frames via GStreamer `vapostproc`.
pub fn available() -> bool {
    if std::env::var_os("LK_DISABLE_VAAPI_CAPTURE").is_some() {
        return false;
    }
    gst::init().is_ok() && gst::ElementFactory::find("vapostproc").is_some()
}

/// The DMA-BUF layouts the GPU reads `format` in. Often not linear: AMD's
/// VA-API driver imports only its own tiled layout.
pub fn modifiers(format: PixelFormat) -> Vec<u64> {
    let Some(sink) = gst::ElementFactory::make("vapostproc")
        .build()
        .ok()
        .and_then(|vpp| vpp.static_pad("sink"))
    else {
        return Vec::new();
    };
    let fourcc = drm_fourcc(format);
    let caps = sink.pad_template_caps();
    caps.iter_with_features()
        .filter(|(_, features)| features.contains(gst_alloc::CAPS_FEATURE_MEMORY_DMABUF))
        .filter_map(|(structure, _)| structure.value("drm-format").ok())
        .flat_map(|value| match value.get::<gst::List>() {
            Ok(list) => list.iter().filter_map(|v| v.get::<String>().ok()).collect(),
            Err(_) => value.get::<String>().ok().into_iter().collect::<Vec<_>>(),
        })
        .filter_map(|drm_format| match drm_format.split_once(':') {
            Some((code, modifier)) if code == fourcc => {
                u64::from_str_radix(modifier.trim_start_matches("0x"), 16).ok()
            }
            None if drm_format == fourcc => Some(0),
            _ => None,
        })
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct PipelineKey {
    in_w: u32,
    in_h: u32,
    out_w: u32,
    out_h: u32,
    resolution: Resolution,
    format: PixelFormat,
    modifier: u64,
    gpu_out: bool,
}

struct ActivePipeline {
    key: PipelineKey,
    pipeline: gst::Pipeline,
    appsrc: gst_app::AppSrc,
    allocator: gst_alloc::DmaBufAllocator,
    failed: Arc<AtomicBool>,
}

impl Drop for ActivePipeline {
    fn drop(&mut self) {
        let _ = self.pipeline.set_state(gst::State::Null);
    }
}

type FrameDeliver = Arc<dyn Fn(Resolution, CapturedFrame) + Send + Sync>;

pub struct GpuConverter {
    active: Option<ActivePipeline>,
    layouts: Vec<(PixelFormat, Vec<u64>)>,
    deliver: FrameDeliver,
}

impl GpuConverter {
    /// `None` when the GPU reads no DMA-BUF the screen could come in.
    pub fn new(
        deliver: impl Fn(Resolution, CapturedFrame) + Send + Sync + 'static,
    ) -> Option<Self> {
        if !available() {
            return None;
        }
        let layouts: Vec<_> = PixelFormat::GPU_ALL
            .into_iter()
            .map(|format| (format, modifiers(format)))
            .filter(|(_, modifiers)| !modifiers.is_empty())
            .collect();
        (!layouts.is_empty()).then(|| Self {
            active: None,
            layouts,
            deliver: Arc::new(deliver),
        })
    }

    /// Each pixel format with the DMA-BUF layouts the GPU reads it in.
    pub fn layouts(&self) -> &[(PixelFormat, Vec<u64>)] {
        &self.layouts
    }

    /// Submits `image` to `vapostproc` without blocking PipeWire's capture
    /// callback; converted frames flow out of `appsink`'s `new_sample` callback.
    /// Returns `false` if the GPU pipeline failed so the caller falls back to CPU.
    pub fn push(&mut self, image: &DmaBufImage, resolution: Resolution, want_gpu: bool) -> bool {
        if self
            .active
            .as_ref()
            .is_some_and(|a| a.failed.load(Ordering::Relaxed))
        {
            self.active = None;
            return false;
        }
        let visible = image.visible;
        let (out_w, out_h) = resolution.fit(visible.width, visible.height);
        let key = PipelineKey {
            in_w: image.width,
            in_h: image.height,
            out_w,
            out_h,
            resolution,
            format: image.format,
            modifier: image.modifier,
            gpu_out: want_gpu,
        };
        if self.active.as_ref().is_none_or(|a| a.key != key) {
            self.active = None;
            let Some(pipeline) = build_pipeline(key, self.deliver.clone()) else {
                return false;
            };
            self.active = Some(pipeline);
        }
        let Some(active) = self.active.as_ref() else {
            return false;
        };

        // Duplicate the PipeWire DMA-BUF fd so GStreamer's DmaBufAllocator owns it cleanly.
        let Ok(cloned_fd) = unsafe { BorrowedFd::borrow_raw(image.fd) }.try_clone_to_owned() else {
            return false;
        };
        let dup = std::fs::File::from(cloned_fd);
        // Tiled layouts can need more than `stride * height` bytes.
        let Ok(mem_size) = dup
            .metadata()
            .ok()
            .and_then(|m| usize::try_from(m.len()).ok())
            .ok_or(())
        else {
            return false;
        };
        let dup_fd = dup.into_raw_fd();
        let Ok(mem) = (unsafe { active.allocator.alloc_dmabuf(dup_fd, mem_size) }) else {
            return false;
        };

        let mut buf = gst::Buffer::new();
        {
            let Some(buf_mut) = buf.get_mut() else {
                return false;
            };
            buf_mut.append_memory(mem);
            let gst_fmt = gst_video_format(image.format);
            let _ = gst_video::VideoMeta::add_full(
                buf_mut,
                gst_video::VideoFrameFlags::empty(),
                gst_fmt,
                image.width,
                image.height,
                &[image.offset as usize],
                &[image.stride as i32],
            );
            if (visible.width, visible.height) != (image.width, image.height) {
                gst_video::VideoCropMeta::add(
                    buf_mut,
                    (visible.x, visible.y, visible.width, visible.height),
                );
            }
        }

        active.appsrc.push_buffer(buf).is_ok()
    }
}

fn sample_to_captured(
    sample: gst::Sample,
    key: PipelineKey,
    va_context: &Mutex<Option<gst::Context>>,
) -> Option<CapturedFrame> {
    if key.gpu_out {
        let va_context = va_context.lock().ok()?.clone()?;
        return Some(CapturedFrame {
            width: key.out_w,
            height: key.out_h,
            data: FrameData::Gpu { sample, va_context },
        });
    }

    let out_buf = sample.buffer()?;
    let meta = out_buf.meta::<gst_video::VideoMeta>();
    let map = out_buf.map_readable().ok()?;
    let slice = map.as_slice();

    let (off_y, off_uv, stride_y, stride_uv) = if let Some(meta) = meta {
        (
            meta.offset()[0],
            meta.offset()[1],
            meta.stride()[0] as usize,
            meta.stride()[1] as usize,
        )
    } else {
        (
            0,
            (key.out_w * key.out_h) as usize,
            key.out_w as usize,
            key.out_w as usize,
        )
    };

    // Pack into contiguous NV12 (`out_w * out_h * 3 / 2` bytes).
    let (w, h) = (key.out_w as usize, key.out_h as usize);
    let y_len = w * h;
    let total = y_len + y_len / 2;
    let nv12 = if off_y == 0 && off_uv == y_len && stride_y == w && stride_uv == w {
        slice.get(..total)?.to_vec()
    } else {
        let mut nv12 = vec![0u8; total];
        for row in 0..h {
            let src = off_y + row * stride_y;
            nv12[row * w..(row + 1) * w].copy_from_slice(slice.get(src..src + w)?);
        }
        for row in 0..h / 2 {
            let src = off_uv + row * stride_uv;
            nv12[y_len + row * w..y_len + (row + 1) * w].copy_from_slice(slice.get(src..src + w)?);
        }
        nv12
    };

    Some(CapturedFrame {
        width: key.out_w,
        height: key.out_h,
        data: FrameData::Cpu(nv12),
    })
}

fn build_pipeline(key: PipelineKey, deliver: FrameDeliver) -> Option<ActivePipeline> {
    let pipeline = gst::Pipeline::new();
    let appsrc = gst_app::AppSrc::builder()
        .format(gst::Format::Time)
        .is_live(true)
        .build();

    let drm_fmt = if key.modifier == 0 {
        drm_fourcc(key.format).to_owned()
    } else {
        format!("{}:0x{:016x}", drm_fourcc(key.format), key.modifier)
    };
    let src_caps = gst::Caps::builder("video/x-raw")
        .features([gst_alloc::CAPS_FEATURE_MEMORY_DMABUF])
        .field("format", "DMA_DRM")
        .field("drm-format", &drm_fmt)
        .field("width", key.in_w as i32)
        .field("height", key.in_h as i32)
        .build();
    appsrc.set_caps(Some(&src_caps));

    let colorimetry = if key.out_h >= 720 { "bt709" } else { "bt601" };
    let vpp = gst::ElementFactory::make("vapostproc").build().ok()?;
    let sink_caps = if key.gpu_out {
        gst::Caps::builder("video/x-raw")
            .features(["memory:VAMemory"])
            .field("format", "NV12")
            .field("colorimetry", colorimetry)
            .field("width", key.out_w as i32)
            .field("height", key.out_h as i32)
            .build()
    } else {
        gst::Caps::builder("video/x-raw")
            .field("format", "NV12")
            .field("colorimetry", colorimetry)
            .field("width", key.out_w as i32)
            .field("height", key.out_h as i32)
            .build()
    };
    let appsink = gst_app::AppSink::builder()
        .caps(&sink_caps)
        .sync(false)
        .drop(true)
        .max_buffers(2)
        .build();
    if key.gpu_out {
        add_video_meta_probe(&appsink);
    }

    let va_context: Arc<Mutex<Option<gst::Context>>> = Arc::new(Mutex::new(None));
    let cb_va_ctx = va_context.clone();
    appsink.set_callbacks(
        gst_app::AppSinkCallbacks::builder()
            .new_sample(move |sink| {
                let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                if let Some(frame) = sample_to_captured(sample, key, &cb_va_ctx) {
                    deliver(key.resolution, frame);
                }
                Ok(gst::FlowSuccess::Ok)
            })
            .build(),
    );

    let failed = Arc::new(AtomicBool::new(false));
    if let Some(bus) = pipeline.bus() {
        let failed = failed.clone();
        let bus_va_ctx = va_context.clone();
        bus.set_sync_handler(move |_, msg| {
            match msg.view() {
                gst::MessageView::Error(_) => {
                    failed.store(true, Ordering::Relaxed);
                }
                gst::MessageView::HaveContext(hc) => {
                    let ctx = hc.context();
                    if ctx.context_type() == "gst.va.display.handle"
                        && let Ok(mut slot) = bus_va_ctx.lock()
                    {
                        *slot = Some(ctx);
                    }
                }
                _ => {}
            }
            gst::BusSyncReply::Drop
        });
    }

    pipeline
        .add_many([appsrc.upcast_ref(), &vpp, appsink.upcast_ref()])
        .ok()?;
    gst::Element::link_many([appsrc.upcast_ref(), &vpp, appsink.upcast_ref()]).ok()?;
    pipeline.set_state(gst::State::Playing).ok()?;
    if key.gpu_out
        && va_context.lock().ok().is_some_and(|s| s.is_none())
        && let Some(ctx) = vpp.context("gst.va.display.handle")
        && let Ok(mut slot) = va_context.lock()
    {
        *slot = Some(ctx);
    }

    Some(ActivePipeline {
        key,
        pipeline,
        appsrc,
        allocator: gst_alloc::DmaBufAllocator::new(),
        failed,
    })
}

fn add_video_meta_probe(appsink: &gst_app::AppSink) {
    if let Some(sink_pad) = appsink.static_pad("sink") {
        sink_pad.add_probe(gst::PadProbeType::QUERY_DOWNSTREAM, |_, info| {
            if let Some(gst::PadProbeData::Query(query)) = &mut info.data
                && let gst::QueryViewMut::Allocation(alloc) = query.view_mut()
            {
                alloc.add_allocation_meta::<gst_video::VideoMeta>(None);
            }
            gst::PadProbeReturn::Ok
        });
    }
}

fn drm_fourcc(format: PixelFormat) -> &'static str {
    match format {
        PixelFormat::Bgrx => "XR24",
        PixelFormat::Bgra => "AR24",
        PixelFormat::Rgbx => "XB24",
        PixelFormat::Rgba => "AB24",
        _ => "",
    }
}

fn gst_video_format(format: PixelFormat) -> gst_video::VideoFormat {
    match format {
        PixelFormat::Bgrx => gst_video::VideoFormat::Bgrx,
        PixelFormat::Bgra => gst_video::VideoFormat::Bgra,
        PixelFormat::Rgbx => gst_video::VideoFormat::Rgbx,
        PixelFormat::Rgba => gst_video::VideoFormat::Rgba,
        _ => gst_video::VideoFormat::Bgrx,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDTH: u32 = 640;
    const HEIGHT: u32 = 480;

    /// A `videotestsrc` pattern rendered into GPU memory in the GPU's own
    /// layout, with what the capture would hand over for it. The pipeline and
    /// sample keep the DMA-BUF alive.
    struct GpuFrame {
        _pipeline: gst::Pipeline,
        _sample: gst::Sample,
        image: DmaBufImage,
    }

    fn gpu_frame(pattern: &str) -> GpuFrame {
        gst::init().unwrap();
        let modifier = *modifiers(PixelFormat::Bgrx)
            .first()
            .expect("the GPU imports some BGRx layout");
        let pipeline = gst::parse::launch(&format!(
            "videotestsrc num-buffers=1 pattern={pattern} \
             ! video/x-raw,format=BGRx,width={WIDTH},height={HEIGHT} ! vapostproc \
             ! video/x-raw(memory:DMABuf),format=DMA_DRM,drm-format=XR24:0x{modifier:016x} \
             ! appsink name=sink"
        ))
        .unwrap()
        .downcast::<gst::Pipeline>()
        .unwrap();
        let sink = pipeline
            .by_name("sink")
            .unwrap()
            .downcast::<gst_app::AppSink>()
            .unwrap();
        add_video_meta_probe(&sink);
        pipeline.set_state(gst::State::Playing).unwrap();
        let sample = sink.pull_sample().expect("the GPU renders a frame");
        let buffer = sample.buffer().unwrap();
        let memory = buffer
            .peek_memory(0)
            .downcast_memory_ref::<gst_alloc::DmaBufMemory>()
            .unwrap();
        let meta = buffer.meta::<gst_video::VideoMeta>().unwrap();
        let image = DmaBufImage {
            fd: memory.fd(),
            offset: (memory.offset() + meta.offset()[0]) as u32,
            stride: meta.stride()[0] as u32,
            width: WIDTH,
            height: HEIGHT,
            visible: Region {
                x: 0,
                y: 0,
                width: WIDTH,
                height: HEIGHT,
            },
            format: PixelFormat::Bgrx,
            modifier,
        };
        GpuFrame {
            _pipeline: pipeline,
            _sample: sample,
            image,
        }
    }

    fn convert_sync(image: &DmaBufImage, resolution: Resolution, want_gpu: bool) -> CapturedFrame {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut gpu = GpuConverter::new(move |_, frame| {
            let _ = tx.send(frame);
        })
        .expect("GPU converter available");
        assert!(gpu.push(image, resolution, want_gpu));
        rx.recv_timeout(std::time::Duration::from_secs(2))
            .expect("GPU emitted frame")
    }

    #[test]
    #[ignore = "needs VA-API"]
    fn a_frame_in_the_gpus_own_layout_is_converted() {
        let white = gpu_frame("white");
        let frame = convert_sync(&white.image, Resolution::Source, false);
        assert_eq!((frame.width, frame.height), (WIDTH, HEIGHT));
        let luma = &frame.cpu_nv12().unwrap()[..(WIDTH * HEIGHT) as usize];
        assert!(
            luma.iter().all(|&y| y >= 230),
            "white came out as {}",
            luma[0]
        );
    }

    #[test]
    #[ignore = "needs VA-API"]
    fn only_the_visible_region_is_sent() {
        let mut bars = gpu_frame("smpte");
        // GStreamer's SMPTE bars start with a white bar, then colours.
        bars.image.visible = Region {
            x: 0,
            y: 0,
            width: 64,
            height: 240,
        };
        let frame = convert_sync(&bars.image, Resolution::Source, false);
        assert_eq!((frame.width, frame.height), (64, 240));
        let luma = &frame.cpu_nv12().unwrap()[..64 * 240];
        assert!(
            luma.iter().all(|&y| y >= 230),
            "white bar came out from {:?} to {:?}",
            luma.iter().min(),
            luma.iter().max()
        );
    }

    #[test]
    #[ignore = "needs VA-API"]
    fn zero_copy_gpu_encodes_with_hardware_encoders() {
        use crate::voice::share_settings::Encoder;
        use crate::voice::video::{VideoEncoder, will_encode_on_gpu};

        let white = gpu_frame("smpte");
        let (tx, rx) = std::sync::mpsc::channel();
        let mut gpu = GpuConverter::new(move |_, frame| {
            let _ = tx.send(frame);
        })
        .expect("GPU converter available");

        for setting in [Encoder::H264Gpu, Encoder::Av1] {
            if !will_encode_on_gpu(setting) {
                continue;
            }
            // Exercise live per-frame VAMemory handoff, repeated static frames,
            // dynamic bitrate retuning, forced keyframes, and encoder restart
            // while GpuConverter stays alive on its own GstVaDisplay.
            for pass in 0..2 {
                assert!(gpu.push(&white.image, Resolution::Source, true));
                let first = rx
                    .recv_timeout(std::time::Duration::from_secs(2))
                    .expect("GPU emitted frame");
                assert!(matches!(first.data, FrameData::Gpu { .. }));
                let mut enc = VideoEncoder::new_with_va_context(
                    setting,
                    WIDTH,
                    HEIGHT,
                    60,
                    4_000_000,
                    first.va_context(),
                )
                .expect("start VA-API encoder");
                enc.force_keyframe();
                let mut last = first;
                for i in 0..20 {
                    let frame = if i == 0 {
                        last.clone()
                    } else if pass == 0 || i < 5 {
                        assert!(gpu.push(&white.image, Resolution::Source, true));
                        let f = rx
                            .recv_timeout(std::time::Duration::from_secs(2))
                            .expect("GPU emitted frame");
                        assert!(matches!(f.data, FrameData::Gpu { .. }));
                        last = f.clone();
                        f
                    } else {
                        last.clone()
                    };
                    if i == 3 {
                        enc.set_bitrate(1_500_000);
                    }
                    if i == 10 {
                        enc.force_keyframe();
                    }
                    if i == 14 {
                        enc.set_bitrate(4_000_000);
                    }
                    let pkt = enc
                        .encode_frame(&frame)
                        .expect("encode GPU VAMemory frame")
                        .expect("produced packet");
                    assert!(!pkt.data.is_empty(), "{setting:?} emitted empty packet");
                }
            }
        }
    }

    #[tokio::test]
    #[ignore = "needs VA-API"]
    async fn gpu_frame_reads_back_for_preview() {
        let blue = gpu_frame("blue");
        let frame = Arc::new(convert_sync(&blue.image, Resolution::Source, true));
        assert!(matches!(frame.data, FrameData::Gpu { .. }));

        let (frames, tap) = super::super::preview_frames::channel();
        let next = tokio::spawn(async move { frames.next().await });
        while !next.is_finished() {
            tap.answer(&frame);
            tokio::task::yield_now().await;
        }
        let preview = next.await.unwrap().expect("GPU preview handle");
        assert_eq!(
            (preview.captured().width, preview.captured().height),
            (WIDTH, HEIGHT)
        );

        // Hardware vapostproc downscale + YUV->BGRA (including odd width) & JPEG.
        let mut converter = crate::voice::frame_pixels::PreviewConverter::default();
        let bgra = converter.bgra(&preview, 321).expect("GPU BGRA preview");
        assert!(
            converter.uses_gpu(),
            "expected hardware vapostproc preview path"
        );
        assert_eq!(bgra.dimensions(), (321, 240));
        let [b, g, r, a] = bgra.get_pixel(160, 120).0;
        assert!(
            b > 200 && g < 70 && r < 70 && a == 255,
            "expected blue BGRA, got [{b}, {g}, {r}, {a}]"
        );
        // Second frame reuses the active vapostproc pipeline.
        let bgra2 = converter.bgra(&preview, 321).expect("reused GPU pipeline");
        assert_eq!(bgra2.dimensions(), (321, 240));

        // Verify the uploaded JPEG decodes back as blue (catches RGBA/ABGR channel bugs).
        let jpeg = crate::voice::preview_image::encode(&preview).expect("preview jpeg");
        assert_eq!(&jpeg[..3], &[0xFF, 0xD8, 0xFF]);
        let decoded = image::load_from_memory(&jpeg)
            .expect("decode preview jpeg")
            .into_rgb8();
        let [jr, jg, jb] = decoded
            .get_pixel(decoded.width() / 2, decoded.height() / 2)
            .0;
        assert!(
            jb > 200 && jg < 70 && jr < 70,
            "expected blue JPEG, got RGB [{jr}, {jg}, {jb}]"
        );

        // Ensure the VAMemory surface still encodes cleanly after GPU preview scaling.
        use crate::voice::share_settings::Encoder;
        use crate::voice::video::{VideoEncoder, will_encode_on_gpu};
        if will_encode_on_gpu(Encoder::Av1) {
            let mut enc = VideoEncoder::new_with_va_context(
                Encoder::Av1,
                WIDTH,
                HEIGHT,
                60,
                4_000_000,
                frame.va_context(),
            )
            .expect("start VA-API AV1 encoder");
            let pkt = enc
                .encode_frame(&frame)
                .expect("encode after preview readback")
                .expect("produced packet");
            assert!(!pkt.data.is_empty());
        }
    }
}
