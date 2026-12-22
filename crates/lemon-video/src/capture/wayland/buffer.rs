use std::fs::File;
use std::os::fd::{AsFd as _, OwnedFd};
use std::path::PathBuf;

use anyhow::Context as _;
use gbm::BufferObjectFlags;
use memmap2::MmapRaw;
use rustix::fs::MemfdFlags;
use wayland_client::QueueHandle;
use wayland_client::protocol::wl_buffer::WlBuffer;
use wayland_client::protocol::wl_shm::{self, WlShm};
use wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_buffer_params_v1;
use wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1;

use super::constraints::Constraints;
use super::session::Capturing;
use crate::capture::cpu::PixelFormat;
use crate::capture::fourcc;

const LINEAR: u64 = 0;

pub struct Buffer {
    pub wayland: WlBuffer,
    pub storage: Storage,
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub pixels: PixelFormat,
}

pub enum Storage {
    Memory(MmapRaw),
    Gpu {
        fd: OwnedFd,
        offset: u32,
        modifier: u64,
    },
}

impl Drop for Buffer {
    fn drop(&mut self) {
        self.wayland.destroy();
    }
}

impl Buffer {
    pub fn on_gpu(
        dmabuf: &ZwpLinuxDmabufV1,
        constraints: &Constraints,
        layouts: &[(PixelFormat, Vec<u64>)],
        queue: &QueueHandle<Capturing>,
    ) -> anyhow::Result<Self> {
        let device = constraints.device.context("no graphics device was named")?;
        let device = gbm::Device::new(
            File::options()
                .read(true)
                .write(true)
                .open(render_node(device)?)?,
        )?;
        let (width, height) = (constraints.width, constraints.height);
        for (pixels, modifiers) in constraints.shared_layouts(layouts) {
            let Some(format) =
                fourcc::code(pixels).and_then(|code| gbm::Format::try_from(code).ok())
            else {
                continue;
            };
            let single: Vec<_> = modifiers
                .into_iter()
                .filter(|&modifier| {
                    modifier == LINEAR
                        || device.format_modifier_plane_count(format, modifier.into()) == Some(1)
                })
                .map(gbm::Modifier::from)
                .collect();
            let Ok(picture) = device.create_buffer_object_with_modifiers2::<()>(
                width,
                height,
                format,
                single.into_iter(),
                BufferObjectFlags::RENDERING,
            ) else {
                continue;
            };
            let fd = picture.fd_for_plane(0)?;
            let (offset, stride) = (picture.offset(0), picture.stride_for_plane(0));
            let modifier = u64::from(picture.modifier());
            let params = dmabuf.create_params(queue, ());
            params.add(
                fd.as_fd(),
                0,
                offset,
                stride,
                (modifier >> 32) as u32,
                modifier as u32,
            );
            let wayland = params.create_immed(
                width as i32,
                height as i32,
                format as u32,
                zwp_linux_buffer_params_v1::Flags::empty(),
                queue,
                (),
            );
            params.destroy();
            return Ok(Self {
                wayland,
                storage: Storage::Gpu {
                    fd,
                    offset,
                    modifier,
                },
                width,
                height,
                stride,
                pixels,
            });
        }
        anyhow::bail!("the desktop and the video converter share no graphics format")
    }

    pub fn in_memory(
        shm: &WlShm,
        constraints: &Constraints,
        queue: &QueueHandle<Capturing>,
    ) -> anyhow::Result<Self> {
        let &(pixels, code) = constraints
            .memory
            .first()
            .context("the desktop offers no format we can read")?;
        let (width, height) = (constraints.width, constraints.height);
        let stride = width.checked_mul(4).context("the picture is too wide")?;
        let size = i32::try_from(u64::from(stride) * u64::from(height))?;
        let file = File::from(rustix::fs::memfd_create(
            "lemon-capture",
            MemfdFlags::CLOEXEC,
        )?);
        file.set_len(size as u64)?;
        let map = MmapRaw::map_raw(&file)?;
        let pool = shm.create_pool(file.as_fd(), size, queue, ());
        let wayland = pool.create_buffer(
            0,
            width as i32,
            height as i32,
            stride as i32,
            wl_shm::Format::try_from(code).map_err(|()| anyhow::anyhow!("unknown format"))?,
            queue,
            (),
        );
        pool.destroy();
        Ok(Self {
            wayland,
            storage: Storage::Memory(map),
            width,
            height,
            stride,
            pixels,
        })
    }

    pub fn fits(&self, constraints: &Constraints) -> bool {
        let offered = match &self.storage {
            Storage::Memory(_) => constraints
                .memory
                .iter()
                .any(|(pixels, _)| *pixels == self.pixels),
            Storage::Gpu { modifier, .. } => constraints
                .gpu
                .iter()
                .any(|(pixels, modifiers)| *pixels == self.pixels && modifiers.contains(modifier)),
        };
        offered && (self.width, self.height) == (constraints.width, constraints.height)
    }
}

fn render_node(device: u64) -> anyhow::Result<PathBuf> {
    let (major, minor) = (rustix::fs::major(device), rustix::fs::minor(device));
    let siblings = format!("/sys/dev/char/{major}:{minor}/device/drm");
    std::fs::read_dir(siblings)?
        .flatten()
        .map(|entry| entry.file_name())
        .find(|name| name.to_string_lossy().starts_with("renderD"))
        .map(|name| PathBuf::from("/dev/dri").join(name))
        .context("the graphics device can't render")
}
