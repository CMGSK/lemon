//! Sends a synthetic screen share between two in-process peer connections and
//! checks that the receiver decodes it on the GPU with VA-API. Connects to no
//! server. Needs a VA-API capable GPU, so it is ignored by default:
//!
//!     cargo test --test vaapi_loopback -- --ignored --nocapture

use std::time::Duration;

use livekit::webrtc::native::yuv_helper;
use livekit::webrtc::prelude::*;
use livekit::webrtc::stats::RtcStats;
use livekit::webrtc::video_frame::native::VideoFrameBufferExt as _;
use livekit::webrtc::video_frame::native::{DmaBufPixelFormat, NativeBuffer};
use webrtc_sys::vaapi_capture::{self, Converter};
use webrtc_sys::vaapi_dmabuf::{self, DmaBufFrame};
use webrtc_sys::vaapi_encoder;
use webrtc_sys::video_frame_buffer::ffi::read_dmabuf_i420;

#[allow(dead_code)]
#[path = "../src/voice/stats.rs"]
mod stats;

#[allow(dead_code)]
#[path = "../src/video_surface/dmabuf.rs"]
mod dmabuf;

#[path = "support/loopback.rs"]
mod loopback;

#[path = "support/udmabuf.rs"]
mod udmabuf;

use loopback::Loopback;

const WIDTH: u32 = 1280;
const HEIGHT: u32 = 720;
const FRAMES: usize = 60;

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a VA-API capable GPU"]
async fn h264_is_decoded_on_the_gpu() {
    let _gpu = GPU.lock().await;
    loopback("video/H264").await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a VA-API capable GPU"]
async fn vp9_is_decoded_on_the_gpu() {
    let _gpu = GPU.lock().await;
    loopback("video/VP9").await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a VA-API capable GPU"]
async fn av1_is_decoded_on_the_gpu() {
    let _gpu = GPU.lock().await;
    loopback("video/AV1").await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a VA-API capable GPU"]
async fn av1_follows_a_lower_bitrate_cap() {
    let _gpu = GPU.lock().await;
    const CAP: u64 = 300_000;
    let mut call = Loopback::connect("video/AV1", resolution(), synthetic).await;
    // Let the bandwidth estimate climb well past the cap first, and the
    // encoder follow it, which the policy does after five seconds up.
    for _ in 0..210 {
        call.next_frame().await;
    }
    let before = call.encoder_stats().await;

    let sender = call.transceiver.sender();
    let mut parameters = sender.parameters();
    parameters.encodings[0].max_bitrate = Some(CAP);
    sender.set_parameters(parameters).unwrap();
    // The policy reopens once the target has stayed low for two seconds;
    // skip past it (frames come at 30 fps).
    for _ in 0..90 {
        call.next_frame().await;
    }
    let (bytes, started) = (call.sent_bytes().await, std::time::Instant::now());
    for _ in 0..60 {
        call.next_frame().await;
    }
    let bits = (call.sent_bytes().await - bytes) * 8;
    let rate = bits as f64 / started.elapsed().as_secs_f64();
    let after = call.encoder_stats().await;
    eprintln!(
        "AV1 capped at {CAP}: {rate:.0} bps, keyframes {} -> {}, encoder {:?}",
        before.key_frames_encoded, after.key_frames_encoded, after.encoder_implementation,
    );
    call.close();
    assert_eq!(vaapi_encoder::open_encoders(), 0);

    // Media plus RTP overhead stays near the cap, frames kept flowing, and
    // the GPU encoder took the new rate.
    assert!(rate < CAP as f64 * 1.5, "{rate:.0} bps over a {CAP} cap");
    if vaapi_encoder::encodes_on_gpu("AV1") {
        assert!(after.encoder_implementation.contains("VAAPI"));
        assert!(after.key_frames_encoded > before.key_frames_encoded);
    }
}

#[test]
#[ignore = "needs a VA-API capable GPU"]
fn captured_frames_convert_like_libyuv() {
    let _gpu = GPU.blocking_lock();
    let (Some(rgb), Some(mut converter)) =
        (udmabuf::RgbFrame::new(WIDTH, HEIGHT), Converter::new())
    else {
        assert!(
            !vaapi_capture::available(),
            "VA-API converts but /dev/udmabuf is not ours"
        );
        eprintln!("skipped: no VA-API video processing or /dev/udmabuf");
        return;
    };
    let pixels = bgrx_bars(0);
    rgb.write(&pixels);
    let surface = converter
        .convert(&rgb.describe(), WIDTH, HEIGHT)
        .expect("convert");
    assert_eq!(surface.size(), (WIDTH, HEIGHT));
    let native =
        NativeBuffer::from_dmabuf(surface.luma_fd(), resolution(), DmaBufPixelFormat::NV12);
    // The buffer holds the surface on its own.
    drop(surface);
    assert_eq!(vaapi_dmabuf::live_dmabuf_frames(), 1);
    let gpu = native.to_i420();

    // The preview's readback copies the same planes.
    let mut copied = I420Buffer::new(WIDTH, HEIGHT);
    let (stride_y, stride_u, stride_v) = copied.strides();
    let (y, u, v) = copied.data_mut();
    assert!(read_dmabuf_i420(
        native.get_dmabuf_fd().expect("dmabuf fd"),
        WIDTH as i32,
        HEIGHT as i32,
        y,
        stride_y as i32,
        u,
        stride_u as i32,
        v,
        stride_v as i32,
    ));
    assert_eq!(copied.data(), gpu.data());
    let (y, u, v) = copied.data_mut();
    assert!(!read_dmabuf_i420(
        native.get_dmabuf_fd().expect("dmabuf fd"),
        WIDTH as i32 / 2,
        HEIGHT as i32 / 2,
        y,
        stride_y as i32,
        u,
        stride_u as i32,
        v,
        stride_v as i32,
    ));

    let mut cpu = I420Buffer::new(WIDTH, HEIGHT);
    let (stride_y, stride_u, stride_v) = cpu.strides();
    let (y, u, v) = cpu.data_mut();
    yuv_helper::argb_to_i420(
        &pixels,
        WIDTH * 4,
        y,
        stride_y,
        u,
        stride_u,
        v,
        stride_v,
        WIDTH as i32,
        HEIGHT as i32,
    );

    // Away from the bars' edges, where chroma filters differ, the GPU and
    // libyuv agree to rounding.
    let (gpu_planes, cpu_planes) = (gpu.data(), cpu.data());
    let (gpu_strides, cpu_strides) = (gpu.strides(), cpu.strides());
    for (plane, scale, gpu, cpu, gpu_stride, cpu_stride) in [
        (
            "Y",
            1,
            gpu_planes.0,
            cpu_planes.0,
            gpu_strides.0,
            cpu_strides.0,
        ),
        (
            "U",
            2,
            gpu_planes.1,
            cpu_planes.1,
            gpu_strides.1,
            cpu_strides.1,
        ),
        (
            "V",
            2,
            gpu_planes.2,
            cpu_planes.2,
            gpu_strides.2,
            cpu_strides.2,
        ),
    ] {
        let (width, height) = (WIDTH / scale, HEIGHT / scale);
        let bar = BAR / scale;
        let mut worst = 0;
        for row in 0..height {
            for col in (0..width).filter(|col| (4..bar - 4).contains(&(col % bar))) {
                let gpu = gpu[(row * gpu_stride + col) as usize];
                let cpu = cpu[(row * cpu_stride + col) as usize];
                worst = worst.max(gpu.abs_diff(cpu));
            }
        }
        eprintln!("{plane}: off by at most {worst}");
        assert!(worst <= 2, "{plane} off by {worst}");
    }

    let half = converter
        .convert(&rgb.describe(), WIDTH / 2, HEIGHT / 2)
        .expect("scale");
    assert_eq!(half.size(), (WIDTH / 2, HEIGHT / 2));
    drop((half, native, converter, rgb));
    assert_eq!(vaapi_capture::open_converters(), 0);
    assert_eq!(vaapi_dmabuf::live_dmabuf_frames(), 0);
    // The surfaces' exports and the captured frame are closed.
    assert_eq!(open_dmabufs(), 0);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a VA-API capable GPU"]
async fn av1_encodes_captured_surfaces() {
    encode_captured_surfaces("AV1").await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a VA-API capable GPU"]
async fn h264_encodes_captured_surfaces() {
    encode_captured_surfaces("H264").await;
}

async fn encode_captured_surfaces(codec: &str) {
    let _gpu = GPU.lock().await;
    let (Some(rgb), Some(mut converter)) =
        (udmabuf::RgbFrame::new(WIDTH, HEIGHT), Converter::new())
    else {
        eprintln!("skipped: no VA-API video processing or /dev/udmabuf");
        return;
    };
    let readbacks = vaapi_dmabuf::surface_readbacks();
    let mut call = Loopback::connect(&format!("video/{codec}"), resolution(), move |index| {
        rgb.write(&bgrx_bars(index));
        let surface = converter
            .convert(&rgb.describe(), WIDTH, HEIGHT)
            .expect("convert");
        Box::new(NativeBuffer::from_dmabuf(
            surface.luma_fd(),
            resolution(),
            DmaBufPixelFormat::NV12,
        ))
    })
    .await;
    for _ in 0..FRAMES {
        let frame = call.next_frame().await;
        assert_eq!(
            (frame.buffer.width(), frame.buffer.height()),
            (WIDTH, HEIGHT)
        );
    }
    let expects_hardware = call
        .factory
        .video_encoder_codecs(VideoEncoderBackend::Vaapi)
        .iter()
        .any(|available| available.as_str().eq_ignore_ascii_case(codec));
    let encoder = call.encoder_stats().await;
    eprintln!(
        "{codec} from captured surfaces: encoder {:?}, {} frames, {:.2} ms per frame",
        encoder.encoder_implementation,
        encoder.frames_encoded,
        encoder.total_encode_time * 1000.0 / f64::from(encoder.frames_encoded.max(1)),
    );
    call.close();
    assert_eq!(vaapi_capture::open_converters(), 0);
    assert_eq!(vaapi_dmabuf::live_dmabuf_frames(), 0);
    // The surfaces' exports and the captured frame are closed.
    assert_eq!(open_dmabufs(), 0);
    assert_eq!(vaapi_encoder::open_encoders(), 0);
    if encoder.encoder_implementation.contains("VAAPI") {
        assert_eq!(
            vaapi_dmabuf::surface_readbacks(),
            readbacks,
            "{codec} downloaded a capture surface"
        );
    } else if expects_hardware {
        panic!(
            "expected hardware {codec}, used {}",
            encoder.encoder_implementation
        );
    }
}

async fn loopback(mime_type: &str) {
    let mut call = Loopback::connect(mime_type, resolution(), synthetic).await;
    let mut gpu_frames = 0;
    let mut imported = false;
    for _ in 0..FRAMES {
        let frame = call.next_frame().await;
        let buffer = frame.buffer.as_ref();
        assert!(buffer.width() <= WIDTH && buffer.height() <= HEIGHT);
        // VA-API leaves frames in video memory, or copies them out as NV12;
        // libwebrtc's software decoders output I420.
        match dmabuf_layout(buffer) {
            Some(layout) => {
                gpu_frames += 1;
                if !imported {
                    eprintln!("{mime_type}: {layout:?}");
                    check_import(buffer, &layout);
                    imported = true;
                }
            }
            None if buffer.buffer_type() == VideoBufferType::NV12 => gpu_frames += 1,
            None => {}
        }
    }

    let stats = call.receiver.get_stats().await.unwrap();
    let decoder = stats
        .iter()
        .find_map(|stats| match stats {
            RtcStats::InboundRtp(rtp) if !rtp.inbound.decoder_implementation.is_empty() => {
                Some(&rtp.inbound)
            }
            _ => None,
        })
        .expect("no inbound video stats");
    eprintln!(
        "{mime_type}: {FRAMES} frames, {gpu_frames} from VA-API, decoder {:?}, \
         power efficient {}, {} frames decoded",
        decoder.decoder_implementation, decoder.power_efficient_decoder, decoder.frames_decoded,
    );
    let decoder = decoder.clone();

    let encoder = call.encoder_stats().await;
    eprintln!(
        "{mime_type}: encoder {:?}, power efficient {}, {} frames ({} key), {:.2} ms per frame",
        encoder.encoder_implementation,
        encoder.power_efficient_encoder,
        encoder.frames_encoded,
        encoder.key_frames_encoded,
        encoder.total_encode_time * 1000.0 / f64::from(encoder.frames_encoded.max(1)),
    );

    // Two polls a second apart, as the call task does, with frames drained in
    // between so the decoder keeps going. The call polls one track, so the
    // polls read the report filtered to its receiver.
    let local = |frames| stats::LocalCounters {
        frames,
        convert_time: Duration::from_millis(frames),
        shown: frames,
    };
    let mut drained = FRAMES as u64;
    let track_receiver = call.receiver.receivers().into_iter().next().unwrap();
    let before = track_receiver.get_stats().await.unwrap();
    let before = stats::Snapshot::parse(&before, None, local(drained));
    let started = std::time::Instant::now();
    while started.elapsed() < Duration::from_secs(1) {
        call.next_frame().await;
        drained += 1;
    }
    let after = track_receiver.get_stats().await.unwrap();
    let elapsed = started.elapsed().as_secs_f64();
    let after = stats::Snapshot::parse(&after, None, local(drained));
    let sid = livekit::prelude::TrackSid::try_from("TR_loopback".to_owned()).unwrap();
    let derived = stats::derive(sid, Some(&before), &after, elapsed);
    eprintln!("{derived:#?}");

    drop(track_receiver);
    call.close();
    // Every frame left in video memory went back to the decoder, which
    // closed its DMA-BUFs.
    assert_eq!(vaapi_dmabuf::live_dmabuf_frames(), 0);
    assert_eq!(open_dmabufs(), 0);
    // The encoder closed with the sender.
    assert_eq!(vaapi_encoder::open_encoders(), 0);

    let name = mime_type.strip_prefix("video/").unwrap();
    if vaapi_encoder::encodes_on_gpu(name) {
        assert!(
            encoder.encoder_implementation.contains("VAAPI"),
            "{name} encoded by {}",
            encoder.encoder_implementation
        );
        assert!(encoder.power_efficient_encoder);
    }
    assert_eq!(decoder.decoder_implementation, "VA-API (FFmpeg)");
    assert!(decoder.power_efficient_decoder);
    assert_eq!(gpu_frames, FRAMES);
    let disabled =
        std::env::var("LK_VAAPI_NO_DMABUF").is_ok_and(|value| !value.is_empty() && value != "0");
    assert_eq!(imported, !disabled, "frames left in video memory");

    let video = derived.video.expect("no video stats");
    let codec = video.codec.expect("no codec");
    assert!(codec.starts_with(name), "{codec} is not {name}");
    assert_eq!(video.decoder.as_deref(), Some("VA-API (FFmpeg)"));
    assert_eq!(video.hardware, Some(true));
    let (width, height) = video.resolution.expect("no resolution");
    assert!(width <= WIDTH && height <= HEIGHT && width > 0 && height > 0);
    for (name, rate) in [
        ("decoded fps", video.decoded_fps),
        ("received fps", video.received_fps),
        ("output fps", video.output_fps),
        ("bitrate", video.bitrate),
        ("decode time", video.decode_ms),
        ("convert time", video.convert_ms),
    ] {
        assert!(rate.is_some_and(|rate| rate > 0.0), "{name} is {rate:?}");
    }
    assert!(video.key_frames > 0);
    let connection = derived.connection.expect("no connection stats");
    assert!(connection.local_candidate.is_some());
    assert!(connection.remote_candidate.is_some());
    assert!(!connection.relayed);
}

fn synthetic(index: u32) -> Box<dyn VideoBuffer> {
    Box::new(test_pattern(index))
}

/// A frame of moving gradients, so the encoder has real motion to encode.
fn test_pattern(index: u32) -> I420Buffer {
    let mut buffer = I420Buffer::new(WIDTH, HEIGHT);
    let (stride_y, stride_u, stride_v) = buffer.strides();
    let (y, u, v) = buffer.data_mut();
    for row in 0..HEIGHT {
        for col in 0..WIDTH {
            y[(row * stride_y + col) as usize] = (col + row + index * 4) as u8;
        }
    }
    for row in 0..HEIGHT / 2 {
        for col in 0..WIDTH / 2 {
            u[(row * stride_u + col) as usize] = (col + index) as u8;
            v[(row * stride_v + col) as usize] = (row + index * 2) as u8;
        }
    }
    buffer
}

/// The layout of a frame VA-API left in video memory.
fn dmabuf_layout(buffer: &dyn VideoBuffer) -> Option<DmaBufFrame> {
    vaapi_dmabuf::dmabuf_frame(buffer.as_native()?.get_dmabuf_fd()?)
}

/// Imports the frame into a Vulkan device as the stream surface does, and
/// checks the GPU reads the same samples as the copy out of video memory.
fn check_import(buffer: &dyn VideoBuffer, layout: &DmaBufFrame) {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN,
        flags: wgpu::InstanceFlags::default(),
        backend_options: wgpu::BackendOptions::default(),
        memory_budget_thresholds: wgpu::MemoryBudgetThresholds::default(),
        display: None,
    });
    let adapter = futures::executor::block_on(
        instance.request_adapter(&wgpu::RequestAdapterOptions::default()),
    )
    .expect("no Vulkan adapter");
    let (device, queue) =
        futures::executor::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_features: dmabuf::feature(&adapter),
            ..Default::default()
        }))
        .unwrap();
    assert!(dmabuf::supported(&device), "Vulkan cannot import DMA-BUFs");
    let [luma, chroma] = dmabuf::import(&device, layout).expect("import");

    let i420 = buffer.as_native().unwrap().to_i420();
    let (y, u, v) = i420.data();
    let (stride_y, stride_u, stride_v) = i420.strides();
    let (width, height) = (layout.width as usize, layout.height as usize);
    let luma = read_plane(&device, &queue, &luma);
    for (row, samples) in luma.iter().enumerate() {
        let start = row * stride_y as usize;
        assert_eq!(samples[..], y[start..start + width], "luma row {row}");
    }
    let chroma = read_plane(&device, &queue, &chroma);
    for (row, samples) in chroma.iter().enumerate() {
        let (u, v) = (&u[row * stride_u as usize..], &v[row * stride_v as usize..]);
        let expected: Vec<u8> = (0..width.div_ceil(2)).flat_map(|i| [u[i], v[i]]).collect();
        assert_eq!(*samples, expected, "chroma row {row}");
    }
    assert_eq!((luma.len(), chroma.len()), (height, height.div_ceil(2)));
}

/// The texture's rows, copied back from the GPU.
fn read_plane(device: &wgpu::Device, queue: &wgpu::Queue, texture: &wgpu::Texture) -> Vec<Vec<u8>> {
    let size = texture.size();
    let row = (size.width * texture.format().block_copy_size(None).unwrap()) as usize;
    let stride = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as usize);
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: (stride * size.height as usize) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &readback,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(stride as u32),
                rows_per_image: None,
            },
        },
        size,
    );
    queue.submit([encoder.finish()]);
    readback
        .slice(..)
        .map_async(wgpu::MapMode::Read, |mapped| mapped.unwrap());
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    let mapped = readback.slice(..).get_mapped_range().unwrap();
    mapped
        .chunks(stride)
        .map(|samples| samples[..row].to_vec())
        .collect()
}

/// DMA-BUFs this process holds open.
fn open_dmabufs() -> usize {
    std::fs::read_dir("/proc/self/fd")
        .unwrap()
        .filter_map(|entry| std::fs::read_link(entry.ok()?.path()).ok())
        .filter(|target| target.to_string_lossy().contains("dmabuf"))
        .count()
}

/// Holds the GPU for one test at a time, since the tests count live encoders,
/// converters and surfaces process-wide.
static GPU: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

const BAR: u32 = WIDTH / 8;

fn resolution() -> VideoResolution {
    VideoResolution {
        width: WIDTH,
        height: HEIGHT,
    }
}

/// Eight colour bars as a capturer's BGRX bytes, moved `index` steps left.
fn bgrx_bars(index: u32) -> Vec<u8> {
    const COLOURS: [[u8; 3]; 8] = [
        [235, 235, 235],
        [235, 235, 16],
        [16, 235, 235],
        [16, 235, 16],
        [235, 16, 235],
        [235, 16, 16],
        [16, 16, 235],
        [16, 16, 16],
    ];
    let mut row = Vec::with_capacity((WIDTH * 4) as usize);
    for col in 0..WIDTH {
        let [r, g, b] = COLOURS[((col + index * 8) % WIDTH / BAR) as usize];
        row.extend_from_slice(&[b, g, r, 255]);
    }
    row.repeat(HEIGHT as usize)
}
