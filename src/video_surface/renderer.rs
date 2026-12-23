//! Draws NV12 frames onto a native surface with a wgpu device GPUI does not own.

use std::sync::Arc;

use anyhow::{Context as _, Result, anyhow};
use raw_window_handle::{HasDisplayHandle, RawDisplayHandle, RawWindowHandle};

use super::dmabuf;
use crate::voice::{Colorimetry, Nv12Frame};

/// The native surface to present to, and the display connection it lives on.
#[derive(Debug, Clone, Copy)]
pub struct Target {
    pub display: RawDisplayHandle,
    pub window: RawWindowHandle,
}

// SAFETY: both handles are plain identifiers of the GPUI window's display
// connection and its native subsurface. `StreamSurface` keeps that subsurface
// alive until the presenter thread, which owns the renderer, has joined.
unsafe impl Send for Target {}
unsafe impl Sync for Target {}

impl HasDisplayHandle for Target {
    fn display_handle(
        &self,
    ) -> Result<raw_window_handle::DisplayHandle<'_>, raw_window_handle::HandleError> {
        // SAFETY: see the `Send` implementation above.
        Ok(unsafe { raw_window_handle::DisplayHandle::borrow_raw(self.display) })
    }
}

pub struct Renderer {
    // Declared first so the wgpu surface goes before the device.
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    configured: bool,
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    color_buf: wgpu::Buffer,
    colorimetry: Colorimetry,
    planes: Option<Planes>,
    /// Whether frames in video memory are sampled there, not copied.
    zero_copy: bool,
}

/// The frame's luma and interleaved chroma, sized to the stream.
struct Planes {
    size: (u32, u32),
    luma: wgpu::Texture,
    chroma: wgpu::Texture,
    bind_group: wgpu::BindGroup,
    /// The frame the textures sample in place; none when they hold a copy.
    imported: Option<Arc<Nv12Frame>>,
}

impl Renderer {
    pub fn new(target: Target) -> Result<Self> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN | wgpu::Backends::GL,
            flags: wgpu::InstanceFlags::default(),
            backend_options: wgpu::BackendOptions::default(),
            memory_budget_thresholds: wgpu::MemoryBudgetThresholds::default(),
            display: Some(Box::new(target)),
        });
        // SAFETY: see `Target`.
        let surface = unsafe {
            instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::RawHandle {
                raw_display_handle: Some(target.display),
                raw_window_handle: target.window,
            })?
        };
        let adapter = pollster(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::default(),
            compatible_surface: Some(&surface),
            force_fallback_adapter: false,
            apply_limit_buckets: false,
        }))?;
        let (device, queue) = pollster(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("stream_surface"),
            memory_hints: wgpu::MemoryHints::MemoryUsage,
            ..Default::default()
        }))?;
        let capabilities = surface.get_capabilities(&adapter);
        // The shader writes sRGB-encoded values, so the surface must store them
        // as they are: not an sRGB format, which would encode them again, and
        // not a float one, which the compositor reads as linear light.
        let format = [
            wgpu::TextureFormat::Bgra8Unorm,
            wgpu::TextureFormat::Rgba8Unorm,
        ]
        .into_iter()
        .find(|format| capabilities.formats.contains(format))
        .or_else(|| {
            capabilities.formats.iter().copied().find(|format| {
                !format.has_srgb_suffix() && !matches!(format, wgpu::TextureFormat::Rgba16Float)
            })
        })
        .or_else(|| capabilities.formats.first().copied())
        .context("the stream surface has no formats")?;
        // Presenting must never wait on a hidden surface's frame callbacks,
        // or closing the stream would wait with it.
        let present_mode = [wgpu::PresentMode::Mailbox, wgpu::PresentMode::Immediate]
            .into_iter()
            .find(|mode| capabilities.present_modes.contains(mode))
            .unwrap_or(wgpu::PresentMode::Fifo);
        let zero_copy = dmabuf::supported(&device);
        tracing::debug!(
            "stream surface: {} {:?} {format:?} {present_mode:?}, {}",
            adapter.get_info().name,
            adapter.get_info().backend,
            if zero_copy {
                "imports frames"
            } else {
                "copies frames"
            },
        );
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: 1,
            height: 1,
            present_mode,
            desired_maximum_frame_latency: 1,
            alpha_mode: wgpu::CompositeAlphaMode::Auto,
            color_space: wgpu::SurfaceColorSpace::Auto,
            view_formats: Vec::new(),
        };

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("nv12"),
            source: wgpu::ShaderSource::Wgsl(include_str!("nv12.wgsl").into()),
        });
        let texture = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("nv12"),
            entries: &[
                texture(0),
                texture(1),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("nv12"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("nv12"),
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
                targets: &[Some(format.into())],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("nv12"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let colorimetry = Colorimetry::BT709_LIMITED;
        let color_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("nv12_color"),
            size: 32,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&color_buf, 0, &color_uniform_bytes(colorimetry));
        Ok(Self {
            surface,
            device,
            queue,
            config,
            configured: false,
            pipeline,
            layout,
            sampler,
            color_buf,
            colorimetry,
            planes: None,
            zero_copy,
        })
    }

    /// Matches the surface to its size on screen, in device pixels.
    /// Returns `true` when the surface configuration actually changed.
    pub fn resize(&mut self, (width, height): (u32, u32)) -> bool {
        if width == 0 || height == 0 {
            return false;
        }
        if (width, height) == (self.config.width, self.config.height) && self.configured {
            return false;
        }
        self.config.width = width;
        self.config.height = height;
        self.surface.configure(&self.device, &self.config);
        self.configured = true;
        true
    }

    /// Makes `frame` the one to draw: sampled where the GPU decoded it when
    /// possible, else copied into the plane textures.
    /// NV12 payload bytes uploaded, or zero when both planes were imported.
    pub fn show(&mut self, frame: Arc<Nv12Frame>) -> u64 {
        let colorimetry = frame.colorimetry();
        if colorimetry != self.colorimetry {
            self.colorimetry = colorimetry;
            self.queue
                .write_buffer(&self.color_buf, 0, &color_uniform_bytes(colorimetry));
        }
        if self.zero_copy
            && let Some(dmabuf) = frame.dmabuf()
        {
            // Import each frame freshly so wgpu sees `TextureUses::UNINITIALIZED`
            // and emits a Vulkan layout/cache-invalidation barrier before sampling
            // a VA-API DPB surface overwritten on the video engine.
            match dmabuf::import(&self.device, dmabuf) {
                Ok([luma, chroma]) => {
                    let planes = self.bind(frame.size(), luma, chroma, Some(frame));
                    self.replace(planes);
                    return 0;
                }
                Err(error) => {
                    tracing::warn!(
                        "stream surface: copying frames, as importing one failed: {error:#}"
                    );
                    self.zero_copy = false;
                }
            }
        }
        self.upload(&frame);
        let (w, h) = frame.size();
        u64::from(w) * u64::from(h) + 2 * u64::from(w.div_ceil(2)) * u64::from(h.div_ceil(2))
    }

    /// Holds an imported frame until the GPU has drawn it for the last time,
    /// then polls immediately so surfaces whose draw already completed during
    /// the inter-frame gap return to the VA-API decoder pool right away.
    fn replace(&mut self, planes: Planes) {
        if let Some(previous) = self.planes.replace(planes)
            && previous.imported.is_some()
        {
            self.queue.on_submitted_work_done(move || drop(previous));
            let _ = self.device.poll(wgpu::PollType::Poll);
        }
    }

    fn upload(&mut self, frame: &Nv12Frame) {
        let size = frame.size();
        if self
            .planes
            .as_ref()
            .is_none_or(|planes| planes.size != size || planes.imported.is_some())
        {
            let planes = self.create_planes(size);
            self.replace(planes);
        }
        let planes = self.planes.as_ref().expect("created above");
        let (width, height) = size;
        frame.with_planes(|[(luma, luma_stride), (chroma, chroma_stride)]| {
            self.write(&planes.luma, luma, luma_stride, (width, height));
            self.write(
                &planes.chroma,
                chroma,
                chroma_stride,
                (width.div_ceil(2), height.div_ceil(2)),
            );
        });
    }

    fn write(
        &self,
        texture: &wgpu::Texture,
        data: &[u8],
        stride: u32,
        (width, height): (u32, u32),
    ) {
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            data,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(stride),
                rows_per_image: Some(height),
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
    }

    fn create_planes(&self, (width, height): (u32, u32)) -> Planes {
        let plane = |label, format, width, height| {
            self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
        };
        let luma = plane("luma", wgpu::TextureFormat::R8Unorm, width, height);
        let chroma = plane(
            "chroma",
            wgpu::TextureFormat::Rg8Unorm,
            width.div_ceil(2),
            height.div_ceil(2),
        );
        self.bind((width, height), luma, chroma, None)
    }

    fn create_bind_group(&self, luma: &wgpu::Texture, chroma: &wgpu::Texture) -> wgpu::BindGroup {
        let view = |texture: &wgpu::Texture| texture.create_view(&Default::default());
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("nv12"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view(luma)),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&view(chroma)),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: self.color_buf.as_entire_binding(),
                },
            ],
        })
    }

    fn bind(
        &self,
        size: (u32, u32),
        luma: wgpu::Texture,
        chroma: wgpu::Texture,
        imported: Option<Arc<Nv12Frame>>,
    ) -> Planes {
        let bind_group = self.create_bind_group(&luma, &chroma);
        Planes {
            size,
            luma,
            chroma,
            bind_group,
            imported,
        }
    }

    /// Presents the latest uploaded frame, scaled to the whole surface.
    pub fn draw(&mut self) {
        let (Some(planes), true) = (&self.planes, self.configured) else {
            return;
        };
        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame)
            | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => frame,
            wgpu::CurrentSurfaceTexture::Lost | wgpu::CurrentSurfaceTexture::Outdated => {
                self.surface.configure(&self.device, &self.config);
                return;
            }
            _ => return,
        };
        let view = frame.texture.create_view(&Default::default());
        let mut encoder = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("nv12"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        // The fullscreen triangle overwrites 100% of every
                        // pixel; skip the redundant full-surface clear pass.
                        load: wgpu::LoadOp::DontCare(unsafe { wgpu::LoadOpDontCare::enabled() }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &planes.bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
        self.queue.submit([encoder.finish()]);
        self.queue.present(frame);
        // Reap finished `on_submitted_work_done` callbacks promptly so VA-API
        // surfaces return to the decoder's buffer pool without waiting.
        let _ = self.device.poll(wgpu::PollType::Poll);
    }
}

impl Drop for Renderer {
    /// Waits for the GPU, so the imported frames go back to the decoder now.
    fn drop(&mut self) {
        if let Err(error) = self.device.poll(wgpu::PollType::wait_indefinitely()) {
            tracing::warn!("stream surface: GPU not idle: {error}");
        }
    }
}

fn color_uniform_bytes(colorimetry: Colorimetry) -> [u8; 32] {
    let [y_off, y_scale, rv, gu, gv, bu] = colorimetry.yuv_to_rgb_coeffs();
    let floats = [y_off, y_scale, rv, gu, gv, bu, 0.0, 0.0];
    let mut bytes = [0u8; 32];
    for (chunk, f) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(floats) {
        *chunk = f.to_le_bytes();
    }
    bytes
}

fn pollster<T, E: std::fmt::Display>(future: impl Future<Output = Result<T, E>>) -> Result<T> {
    futures::executor::block_on(future).map_err(|error| anyhow!("{error}"))
}
