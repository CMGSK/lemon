//! Compares what showing one decoded frame costs on the old receive path and
//! the new one, on the same frames, with no window and no server:
//!
//! - old: copy the frame out of video memory as I420, convert it to BGRA on
//!   the CPU into a new image, upload that to a texture and draw it, as the
//!   view did with a GPUI image each frame
//! - new: import the frame's DMA-BUFs into a Vulkan device and draw them with
//!   the NV12 shader, as the stream surface does
//!
//! Prints one `BENCH {json}` line per codec and size.
//!
//!     cargo test --release --test receive_path_bench -- --ignored --nocapture

use std::sync::Arc;
use std::time::{Duration, Instant};

use livekit::webrtc::native::yuv_helper;
use livekit::webrtc::prelude::*;
use livekit::webrtc::video_frame::native::VideoFrameBufferExt as _;
use serde_json::json;
use webrtc_sys::vaapi_dmabuf;

#[allow(dead_code)]
#[path = "../src/video_surface/dmabuf.rs"]
mod dmabuf;

#[path = "../src/voice/live_tests/content.rs"]
mod content;

#[path = "support/loopback.rs"]
mod loopback;

use content::ScrollingPage;
use loopback::Loopback;

/// Frames in a row at full size before measuring.
const WARM_UP: usize = 30;
const WARM_UP_LIMIT: usize = 1800;
const FRAMES: usize = 240;

#[tokio::test(flavor = "multi_thread")]
#[ignore = "benchmark: needs a VA-API capable GPU"]
async fn receive_path() {
    let gpu = Gpu::new();
    for (mime_type, height) in [
        ("video/H264", 1080),
        ("video/AV1", 1080),
        ("video/H264", 1440),
        ("video/AV1", 1440),
    ] {
        let size = VideoResolution {
            width: height * 16 / 9,
            height,
        };
        let mut page = ScrollingPage::new(&size);
        let mut call = Loopback::connect(mime_type, size.clone(), move |_| {
            Box::new(page.next_frame()) as Box<dyn VideoBuffer>
        })
        .await;
        let target = gpu.target((size.width, size.height));
        // Bandwidth estimation starts low, and the sender scales frames down
        // until it climbs.
        let mut full = 0;
        for _ in 0..WARM_UP_LIMIT {
            let frame = call.next_frame().await;
            let buffer = frame.buffer.as_ref();
            // AV1 frames may come out a few rows taller than sent.
            full = if buffer.width() == size.width && buffer.height() >= size.height {
                full + 1
            } else {
                0
            };
            if full == WARM_UP {
                break;
            }
        }
        let (mut old, mut new) = (Timings::default(), Timings::default());
        let mut sizes = std::collections::BTreeMap::<String, usize>::new();
        for index in 0..FRAMES {
            let frame = call.next_frame().await;
            let buffer = frame.buffer.as_ref();
            *sizes
                .entry(format!("{}x{}", buffer.width(), buffer.height()))
                .or_default() += 1;
            // Alternate which goes first, so neither always finds the caches
            // warm from the other.
            if index % 2 == 0 {
                old.push(gpu.old_path(buffer, &target));
                new.push(gpu.new_path(buffer, &target));
            } else {
                new.push(gpu.new_path(buffer, &target));
                old.push(gpu.old_path(buffer, &target));
            }
        }
        call.close();
        let (width, height) = (size.width as usize, size.height as usize);
        let report = json!({
            "codec": mime_type.trim_start_matches("video/"),
            "width": width,
            "height": height,
            "frames": FRAMES,
            "decoded_sizes": sizes,
            "old": old.summary(),
            "new": new.summary(),
            "old_bytes_copied_per_frame": {
                "i420_from_video_memory": width * height * 3 / 2,
                "bgra_image": width * height * 4,
                "bgra_upload": width * height * 4,
            },
            "new_bytes_copied_per_frame": 0,
        });
        println!("BENCH {report}");
    }
}

/// One frame's cost on one path.
#[derive(Clone, Copy)]
struct Timing {
    /// CPU time of the thread doing the work, before the GPU is asked.
    cpu_stage: Duration,
    /// This thread's CPU time for the whole frame.
    cpu: Duration,
    /// Until the GPU finished drawing.
    wall: Duration,
}

#[derive(Default)]
struct Timings(Vec<Timing>);

impl Timings {
    fn push(&mut self, timing: Option<Timing>) {
        self.0.extend(timing);
    }

    fn summary(&self) -> serde_json::Value {
        let stat = |pick: fn(&Timing) -> Duration| {
            let mut ms: Vec<f64> = self.0.iter().map(|t| pick(t).as_secs_f64() * 1e3).collect();
            ms.sort_by(f64::total_cmp);
            let at = |q: f64| {
                ms.get(((ms.len() as f64 - 1.0) * q).round() as usize)
                    .copied()
            };
            json!({
                "mean": ms.iter().sum::<f64>() / ms.len().max(1) as f64,
                "p50": at(0.5),
                "p95": at(0.95),
                "max": ms.last(),
            })
        };
        json!({
            "frames": self.0.len(),
            "cpu_stage_ms": stat(|t| t.cpu_stage),
            "thread_cpu_ms": stat(|t| t.cpu),
            "wall_ms": stat(|t| t.wall),
        })
    }
}

fn thread_cpu() -> Duration {
    // SAFETY: clock_gettime fills the timespec it is given.
    let time = unsafe {
        let mut time = std::mem::zeroed::<libc::timespec>();
        libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut time);
        time
    };
    Duration::new(time.tv_sec as u64, time.tv_nsec as u32)
}

/// A Vulkan device drawing offscreen, with a pipeline for each path.
struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    sampler: wgpu::Sampler,
    bgra: Pipeline,
    nv12: Pipeline,
}

struct Pipeline {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
}

/// What both paths draw into, and the old path's image texture.
struct Target {
    view: wgpu::TextureView,
    image: wgpu::Texture,
    image_bind_group: wgpu::BindGroup,
}

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8Unorm;

const BGRA_SHADER: &str = r"
@group(0) @binding(0) var image: texture_2d<f32>;
@group(0) @binding(1) var linear: sampler;

struct Varyings {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> Varyings {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    var out: Varyings;
    out.position = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    out.uv = uv;
    return out;
}

@fragment
fn fs_main(in: Varyings) -> @location(0) vec4<f32> {
    return textureSample(image, linear, in.uv);
}
";

impl Gpu {
    fn new() -> Self {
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
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let bgra = Pipeline::new(&device, BGRA_SHADER, 1);
        let nv12 = Pipeline::new(&device, include_str!("../src/video_surface/nv12.wgsl"), 2);
        Self {
            device,
            queue,
            sampler,
            bgra,
            nv12,
        }
    }

    fn target(&self, (width, height): (u32, u32)) -> Target {
        let texture = |usage| {
            self.device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: FORMAT,
                usage,
                view_formats: &[],
            })
        };
        let output = texture(wgpu::TextureUsages::RENDER_ATTACHMENT);
        let image = texture(wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST);
        let image_bind_group = self.bind(&self.bgra, &[&image]);
        Target {
            view: output.create_view(&Default::default()),
            image,
            image_bind_group,
        }
    }

    fn bind(&self, pipeline: &Pipeline, textures: &[&wgpu::Texture]) -> wgpu::BindGroup {
        let views: Vec<_> = textures
            .iter()
            .map(|texture| texture.create_view(&Default::default()))
            .collect();
        let mut entries: Vec<_> = views
            .iter()
            .enumerate()
            .map(|(binding, view)| wgpu::BindGroupEntry {
                binding: binding as u32,
                resource: wgpu::BindingResource::TextureView(view),
            })
            .collect();
        entries.push(wgpu::BindGroupEntry {
            binding: views.len() as u32,
            resource: wgpu::BindingResource::Sampler(&self.sampler),
        });
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.layout,
            entries: &entries,
        })
    }

    /// Draws with `bind_group` into the target and waits for the GPU.
    fn draw(&self, pipeline: &Pipeline, bind_group: &wgpu::BindGroup, target: &Target) {
        let mut encoder = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&pipeline.pipeline);
            pass.set_bind_group(0, bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
        self.queue.submit([encoder.finish()]);
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("GPU finishes");
    }

    /// The view before: the frame copied out of video memory as I420,
    /// converted to a new BGRA image, then uploaded and drawn.
    fn old_path(&self, buffer: &dyn VideoBuffer, target: &Target) -> Option<Timing> {
        let (cpu, wall) = (thread_cpu(), Instant::now());
        let i420 = buffer.as_native()?.to_i420();
        let (width, height) = (i420.width(), i420.height());
        let (stride_y, stride_u, stride_v) = i420.strides();
        let (y, u, v) = i420.data();
        let mut bgra = vec![0; width as usize * height as usize * 4];
        yuv_helper::i420_to_argb(
            y,
            stride_y,
            u,
            stride_u,
            v,
            stride_v,
            &mut bgra,
            width * 4,
            width as i32,
            height as i32,
        );
        let pixels = image::RgbaImage::from_raw(width, height, bgra)?;
        let image = Arc::new(gpui_kit::RenderImage::new([image::Frame::new(pixels)]));
        let cpu_stage = thread_cpu() - cpu;
        let bytes = image.as_bytes(0)?;
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &target.image,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: Some(height),
            },
            target.image.size(),
        );
        self.draw(&self.bgra, &target.image_bind_group, target);
        Some(Timing {
            cpu_stage,
            cpu: thread_cpu() - cpu,
            wall: wall.elapsed(),
        })
    }

    /// The stream surface: the frame sampled where the GPU decoded it.
    fn new_path(&self, buffer: &dyn VideoBuffer, target: &Target) -> Option<Timing> {
        let (cpu, wall) = (thread_cpu(), Instant::now());
        let layout = vaapi_dmabuf::dmabuf_frame(buffer.as_native()?.get_dmabuf_fd()?)?;
        let [luma, chroma] = dmabuf::import(&self.device, &layout).ok()?;
        let bind_group = self.bind(&self.nv12, &[&luma, &chroma]);
        let cpu_stage = thread_cpu() - cpu;
        self.draw(&self.nv12, &bind_group, target);
        Some(Timing {
            cpu_stage,
            cpu: thread_cpu() - cpu,
            wall: wall.elapsed(),
        })
    }
}

impl Pipeline {
    fn new(device: &wgpu::Device, source: &str, textures: u32) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        let mut entries: Vec<_> = (0..textures)
            .map(|binding| wgpu::BindGroupLayoutEntry {
                binding,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            })
            .collect();
        entries.push(wgpu::BindGroupLayoutEntry {
            binding: textures,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &entries,
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: None,
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(FORMAT.into())],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        Self { pipeline, layout }
    }
}
