use std::os::fd::AsRawFd as _;

use super::buffer::{Buffer, Storage};
use super::session::Session;
use crate::capture::cpu::{CapturedFrame, CpuConverter, PixelFormat, RgbImage};
use crate::capture::gpu::{DmaBufImage, GpuConverter, Region};
use crate::capture::publisher::Publisher;
use crate::capture::turn::Turn;
use crate::settings::ShareSettings;

pub struct Painter {
    gpu: Option<GpuConverter>,
    cpu: CpuConverter,
}

impl Painter {
    pub fn new() -> Self {
        Self {
            gpu: GpuConverter::new(),
            cpu: CpuConverter::default(),
        }
    }

    pub fn layouts(&self) -> &[(PixelFormat, Vec<u64>)] {
        self.gpu.as_ref().map_or(&[], GpuConverter::layouts)
    }

    pub fn publish(&mut self, session: &Session, publisher: &Publisher) -> bool {
        let Some((buffer, turn)) = session.picture() else {
            return true;
        };
        let settings = publisher.settings();
        let Some(frame) = self.convert(buffer, turn, settings) else {
            return matches!(buffer.storage, Storage::Memory(_));
        };
        publisher.send(settings.resolution, frame);
        true
    }

    pub fn give_up_gpu(&mut self) -> bool {
        self.gpu.take().is_some()
    }

    fn convert(
        &mut self,
        buffer: &Buffer,
        turn: Turn,
        settings: ShareSettings,
    ) -> Option<CapturedFrame> {
        let (width, height) = (buffer.width, buffer.height);
        match &buffer.storage {
            Storage::Gpu {
                fd,
                offset,
                modifier,
            } => self.gpu.as_mut()?.convert(
                &DmaBufImage {
                    fd: fd.as_raw_fd(),
                    offset: *offset,
                    stride: buffer.stride,
                    width,
                    height,
                    visible: Region {
                        x: 0,
                        y: 0,
                        width,
                        height,
                    },
                    format: buffer.pixels,
                    modifier: *modifier,
                    turn,
                },
                settings.resolution,
                crate::codec::will_encode_on_gpu(settings.encoder),
            ),
            Storage::Memory(map) => {
                // SAFETY: the map lives as long as `buffer`, and the desktop only writes new pixels to it.
                let shared = unsafe { std::slice::from_raw_parts(map.as_ptr(), map.len()) };
                let turned;
                let (pixels, (width, height)) = if turn == Turn::Normal {
                    (shared, (width, height))
                } else {
                    turned = turn.undo(shared, buffer.stride as usize, width, height);
                    (turned.as_slice(), turn.upright(width, height))
                };
                self.cpu.convert(
                    &RgbImage {
                        pixels,
                        stride: width * 4,
                        width,
                        height,
                        format: buffer.pixels,
                    },
                    settings.resolution,
                )
            }
        }
    }
}
