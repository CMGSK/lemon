//! A frame on GPUI's own device. Writing a new frame redraws only the
//! texture, so the window presents it without laying out or painting.

use std::cell::RefCell;
use std::sync::Arc;

use anyhow::{Context as _, Result};
use gpui_kit::{Bounds, DevicePixels, Pixels, Size, Window};
use gpui_wgpu::{WgpuContext, WgpuDynamicTexture, wgpu};

pub struct GpuFrame {
    context: WgpuContext,
    /// What GPUI samples. It only takes rendering, so frames go through `source`.
    target: WgpuDynamicTexture,
    source: wgpu::Texture,
    bind_group: wgpu::BindGroup,
    pipeline: wgpu::RenderPipeline,
}

impl GpuFrame {
    /// Holds `pixels`, tightly packed BGRA8 of `size`. Fails where GPUI does
    /// not draw with wgpu, such as before its first window.
    pub fn new(size: Size<DevicePixels>, pixels: &[u8], window: &mut Window) -> Result<Self> {
        let context = gpui_wgpu::wgpu_context().context("GPUI does not draw with wgpu")?;
        let target = context.create_dynamic_texture(size)?;
        let format = context.color_texture_format();
        let (layout, pipeline) = blit(&context.device, format);
        let source = context.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("animation_frame"),
            size: wgpu::Extent3d {
                width: size.width.0 as u32,
                height: size.height.0 as u32,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            // Matches the target's encoding so the copy keeps the bytes as they are.
            format: match format.is_srgb() {
                true => wgpu::TextureFormat::Bgra8UnormSrgb,
                false => wgpu::TextureFormat::Bgra8Unorm,
            },
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let bind_group = context
            .device
            .create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("animation_frame"),
                layout: &layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(
                        &source.create_view(&Default::default()),
                    ),
                }],
            });
        let frame = Self {
            context,
            target,
            source,
            bind_group,
            pipeline,
        };
        let whole = Bounds::new(Default::default(), size);
        frame.write(whole, pixels, window)?;
        Ok(frame)
    }

    /// Replaces `region` with the same region of `pixels`, a whole frame.
    pub fn write(
        &self,
        region: Bounds<DevicePixels>,
        pixels: &[u8],
        window: &mut Window,
    ) -> Result<()> {
        let width = self.source.width();
        let stride = width * 4;
        let (x, y) = (region.origin.x.0 as u32, region.origin.y.0 as u32);
        let (w, h) = (region.size.width.0 as u32, region.size.height.0 as u32);
        self.context.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.source,
                mip_level: 0,
                origin: wgpu::Origin3d { x, y, z: 0 },
                aspect: wgpu::TextureAspect::All,
            },
            &pixels[(y * stride + x * 4) as usize..],
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(stride),
                rows_per_image: None,
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        self.target.render(window, |view| {
            let device = &self.context.device;
            let mut encoder = device.create_command_encoder(&Default::default());
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("animation_frame"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_scissor_rect(x, y, w, h);
                pass.set_pipeline(&self.pipeline);
                pass.set_bind_group(0, &self.bind_group, &[]);
                pass.draw(0..3, 0..1);
            }
            self.context.queue.submit([encoder.finish()]);
            Ok(())
        })
    }

    pub fn paint(&self, bounds: Bounds<Pixels>, window: &mut Window) -> Result<()> {
        self.target.paint(window, bounds)
    }
}

thread_local! {
    /// The copy pipeline, built once per device and format.
    static BLIT: RefCell<Option<Blit>> = const { RefCell::new(None) };
}

#[derive(Clone)]
struct Blit {
    device: Arc<wgpu::Device>,
    format: wgpu::TextureFormat,
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
}

fn blit(
    device: &Arc<wgpu::Device>,
    format: wgpu::TextureFormat,
) -> (wgpu::BindGroupLayout, wgpu::RenderPipeline) {
    let blit = BLIT.with_borrow_mut(|cached| {
        cached
            .as_ref()
            .filter(|blit| Arc::ptr_eq(&blit.device, device) && blit.format == format)
            .cloned()
            .unwrap_or_else(|| cached.insert(build(device, format)).clone())
    });
    (blit.layout, blit.pipeline)
}

fn build(device: &Arc<wgpu::Device>, format: wgpu::TextureFormat) -> Blit {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("animation_blit"),
        source: wgpu::ShaderSource::Wgsl(include_str!("blit.wgsl").into()),
    });
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("animation_blit"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        }],
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("animation_blit"),
        bind_group_layouts: &[Some(&layout)],
        immediate_size: 0,
    });
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("animation_blit"),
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
    Blit {
        device: device.clone(),
        format,
        layout,
        pipeline,
    }
}
