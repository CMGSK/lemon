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
#[ignore = "needs OpenGL/EGL DMA-BUF"]
fn opengl_dmabuf_converter_converts_tiled_and_cropped_frames() {
    gst::init().unwrap();
    let layouts = opengl_layouts();
    assert!(
        !layouts.is_empty(),
        "glupload should advertise EGL DMA-BUF modifiers"
    );
    eprintln!(
        "opengl dmabuf layouts: {:?}",
        layouts
            .iter()
            .map(|(f, m)| (*f, m.len()))
            .collect::<Vec<_>>()
    );

    let white = gpu_frame("white");
    let (tx, rx) = std::sync::mpsc::channel();
    let mut gpu = GpuConverter {
        backend: GpuBackend::OpenGl,
        active: None,
        layouts,
        deliver: Arc::new(move |_, frame| {
            let _ = tx.send(frame);
        }),
    };
    assert!(gpu.push(&white.image, Resolution::Source, true));
    let frame = rx
        .recv_timeout(std::time::Duration::from_secs(3))
        .expect("OpenGL GPU converter emitted frame");
    assert_eq!((frame.width, frame.height), (WIDTH, HEIGHT));
    let luma = &frame.cpu_nv12().expect("CPU NV12 from gldownload")[..(WIDTH * HEIGHT) as usize];
    assert!(
        luma.iter().all(|&y| y >= 230),
        "white came out as {}",
        luma[0]
    );

    // Also test cropped visible region (e.g., window capture with padding).
    let mut bars = gpu_frame("smpte");
    bars.image.visible = Region {
        x: 0,
        y: 0,
        width: 64,
        height: 240,
    };
    assert!(gpu.push(&bars.image, Resolution::Source, false));
    let cropped = rx
        .recv_timeout(std::time::Duration::from_secs(3))
        .expect("OpenGL GPU converter emitted cropped frame");
    assert_eq!((cropped.width, cropped.height), (64, 240));
    let crop_luma = &cropped.cpu_nv12().unwrap()[..64 * 240];
    assert!(
        crop_luma.iter().all(|&y| y >= 230),
        "cropped white bar came out from {:?} to {:?}",
        crop_luma.iter().min(),
        crop_luma.iter().max()
    );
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
