//! Samples a frame where the GPU decoded it, by importing its DMA-BUFs into
//! the stream surface's Vulkan device.

use std::os::fd::BorrowedFd;

use crate::voice::{DmaBufFrame, DmaBufPlane};
use anyhow::{Context as _, Result, anyhow};
use wgpu::hal::api::Vulkan;

pub fn supported(device: &wgpu::Device) -> bool {
    // SAFETY: only inspects the Vulkan device's enabled extension list.
    let Some(hal) = (unsafe { device.as_hal::<Vulkan>() }) else {
        return false;
    };
    let exts = hal.enabled_device_extensions();
    exts.contains(&c"VK_EXT_external_memory_dma_buf")
        && exts.contains(&c"VK_EXT_image_drm_format_modifier")
        && exts.contains(&c"VK_KHR_external_memory_fd")
}

/// Luma and interleaved chroma textures over the frame's video memory. They
/// read garbage once the frame is gone, so keep it until the GPU is done.
pub fn import(device: &wgpu::Device, frame: &DmaBufFrame) -> Result<[wgpu::Texture; 2]> {
    let (width, height) = (frame.width as u32, frame.height as u32);
    let [luma, chroma] = &frame.planes;
    Ok([
        plane(device, luma, wgpu::TextureFormat::R8Unorm, (width, height))?,
        plane(
            device,
            chroma,
            wgpu::TextureFormat::Rg8Unorm,
            (width.div_ceil(2), height.div_ceil(2)),
        )?,
    ])
}

fn plane(
    device: &wgpu::Device,
    plane: &DmaBufPlane,
    format: wgpu::TextureFormat,
    (width, height): (u32, u32),
) -> Result<wgpu::Texture> {
    // SAFETY: the frame owns the fd and outlives this call. Vulkan takes the
    // duplicate.
    let fd = unsafe { BorrowedFd::borrow_raw(plane.fd) }.try_clone_to_owned()?;
    let size = wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    };
    let raw = {
        // SAFETY: the raw device is only used to create the texture below.
        let hal = unsafe { device.as_hal::<Vulkan>() }.context("not a Vulkan device")?;
        let desc = wgpu::hal::TextureDescriptor {
            label: Some("stream plane"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUses::RESOURCE,
            memory_flags: wgpu::hal::MemoryFlags::empty(),
            view_formats: Vec::new(),
            texture_binding_view_dimension: None,
        };
        // SAFETY: the fd holds a `width`×`height` plane of `format` at the
        // given offset and pitch, laid out as `modifier` says.
        unsafe {
            hal.texture_from_dmabuf_fd(
                fd,
                &desc,
                plane.modifier,
                plane.pitch.into(),
                plane.offset.into(),
            )
        }
        .map_err(|error| anyhow!("{error}"))?
    };
    let desc = wgpu::TextureDescriptor {
        label: Some("stream plane"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
        texture_binding_view_dimension: None,
    };
    // SAFETY: `raw` was created on this device from a matching descriptor and
    // already holds the decoded frame's plane data (`cleared: true`).
    Ok(unsafe {
        device.create_texture_from_hal::<Vulkan>(raw, &desc, wgpu::TextureUses::UNINITIALIZED, true)
    })
}
