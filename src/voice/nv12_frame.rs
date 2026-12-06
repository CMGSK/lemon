//! Decoded frames in NV12, the layout the stream surface samples.

use std::sync::{Arc, OnceLock};

use gpui_kit::RenderImage;
use livekit::webrtc::native::yuv_helper;
use livekit::webrtc::prelude::{I420Buffer, NV12Buffer, VideoBuffer, VideoBufferType};
use livekit::webrtc::video_frame::native::VideoFrameBufferExt as _;
use webrtc_sys::vaapi_dmabuf::DmaBufFrame;

/// A decoded frame in NV12: still in video memory as DMA-BUFs when the GPU
/// decoded it, else in system memory.
pub struct Nv12Frame {
    /// Owns the DMA-BUFs `dmabuf` names, or the NV12 samples.
    buffer: Box<dyn VideoBuffer>,
    dmabuf: Option<DmaBufFrame>,
    /// A frame in video memory, copied out the first time its samples are read.
    copied: OnceLock<NV12Buffer>,
}

impl Nv12Frame {
    pub(super) fn new(buffer: Box<dyn VideoBuffer>) -> Option<Self> {
        let dmabuf = dmabuf(buffer.as_ref());
        let buffer = if dmabuf.is_some() || buffer.as_nv12().is_some() {
            buffer
        } else {
            Box::new(to_nv12(buffer.as_ref())?)
        };
        Some(Self {
            buffer,
            dmabuf,
            copied: OnceLock::new(),
        })
    }

    pub fn size(&self) -> (u32, u32) {
        (self.buffer.width(), self.buffer.height())
    }

    /// The frame's planes in video memory. Their fds close with the frame.
    pub fn dmabuf(&self) -> Option<&DmaBufFrame> {
        self.dmabuf.as_ref()
    }

    /// Luma, then interleaved chroma, each with its row stride in bytes. A
    /// frame in video memory is copied out on the first call.
    pub fn planes(&self) -> [(&[u8], u32); 2] {
        let nv12 = self.nv12();
        let (y, uv) = nv12.data();
        let (stride_y, stride_uv) = nv12.strides();
        [(y, stride_y), (uv, stride_uv)]
    }

    fn nv12(&self) -> &NV12Buffer {
        if let Some(nv12) = self.buffer.as_nv12() {
            return nv12;
        }
        self.copied.get_or_init(|| {
            to_nv12(self.buffer.as_ref()).unwrap_or_else(|| {
                let (width, height) = self.size();
                NV12Buffer::new(width, height)
            })
        })
    }

    /// For windows that cannot host the stream surface.
    pub fn to_render_image(&self) -> Arc<RenderImage> {
        let (width, height) = self.size();
        let [(y, stride_y), (uv, stride_uv)] = self.planes();
        let mut pixels = image::RgbaImage::new(width, height);
        yuv_helper::nv12_to_argb(
            y,
            stride_y,
            uv,
            stride_uv,
            &mut pixels,
            width * 4,
            width as i32,
            height as i32,
        );
        Arc::new(RenderImage::new([image::Frame::new(pixels)]))
    }
}

#[cfg(target_os = "linux")]
fn dmabuf(buffer: &dyn VideoBuffer) -> Option<DmaBufFrame> {
    let fd = buffer.as_native()?.get_dmabuf_fd()?;
    webrtc_sys::vaapi_dmabuf::dmabuf_frame(fd)
}

#[cfg(not(target_os = "linux"))]
fn dmabuf(_: &dyn VideoBuffer) -> Option<DmaBufFrame> {
    None
}

fn to_nv12(buffer: &dyn VideoBuffer) -> Option<NV12Buffer> {
    let converted;
    let i420 = match buffer.buffer_type() {
        VideoBufferType::I420 => buffer.as_i420()?,
        _ => {
            converted = to_i420(buffer)?;
            &converted
        }
    };
    let (width, height) = (i420.width(), i420.height());
    let mut nv12 = NV12Buffer::new(width, height);
    let (stride_y, stride_u, stride_v) = i420.strides();
    let (y, u, v) = i420.data();
    let (out_stride_y, out_stride_uv) = nv12.strides();
    let (out_y, out_uv) = nv12.data_mut();
    yuv_helper::i420_to_nv12(
        y,
        stride_y,
        u,
        stride_u,
        v,
        stride_v,
        out_y,
        out_stride_y,
        out_uv,
        out_stride_uv,
        width as i32,
        height as i32,
    );
    Some(nv12)
}

fn to_i420(buffer: &dyn VideoBuffer) -> Option<I420Buffer> {
    Some(match buffer.buffer_type() {
        VideoBufferType::Native => buffer.as_native()?.to_i420(),
        VideoBufferType::I420A => buffer.as_i420a()?.to_i420(),
        VideoBufferType::I422 => buffer.as_i422()?.to_i420(),
        VideoBufferType::I444 => buffer.as_i444()?.to_i420(),
        VideoBufferType::I010 => buffer.as_i010()?.to_i420(),
        _ => return None,
    })
}

#[cfg(test)]
/// GPUI stores render images as BGRA, which libyuv calls ARGB.
fn i420_to_bgra(buffer: &I420Buffer) -> Vec<u8> {
    let (width, height) = (buffer.width(), buffer.height());
    let (stride_y, stride_u, stride_v) = buffer.strides();
    let (y, u, v) = buffer.data();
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
    bgra
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nv12_image_matches_the_planar_path() {
        let mut buffer = NV12Buffer::new(17, 9);
        let (y, uv) = buffer.data_mut();
        for (i, sample) in y.iter_mut().enumerate() {
            *sample = (i * 13) as u8;
        }
        for (i, sample) in uv.iter_mut().enumerate() {
            *sample = (i * 37) as u8;
        }
        let expected = i420_to_bgra(&buffer.to_i420());
        let frame = Nv12Frame::new(Box::new(buffer)).unwrap();
        assert!(frame.dmabuf().is_none());
        assert_eq!(frame.to_render_image().as_bytes(0).unwrap(), expected);
    }

    #[test]
    fn i420_frames_become_nv12() {
        let mut buffer = I420Buffer::new(4, 2);
        let (y, u, v) = buffer.data_mut();
        y.fill(81);
        u.fill(90);
        v.fill(240);
        let frame = Nv12Frame::new(Box::new(buffer)).unwrap();
        let [(y, _), (uv, _)] = frame.planes();
        assert!(y[..4].iter().all(|&sample| sample == 81));
        assert_eq!(&uv[..4], &[90, 240, 90, 240]);
    }

    #[test]
    fn red_converts_to_bgra_red() {
        let mut buffer = I420Buffer::new(4, 2);
        let (y, u, v) = buffer.data_mut();
        y.fill(81);
        u.fill(90);
        v.fill(240);
        let bgra = i420_to_bgra(&buffer);
        assert_eq!(bgra.len(), 4 * 2 * 4);
        let (pixels, rest) = bgra.as_chunks::<4>();
        assert!(rest.is_empty());
        for pixel in pixels {
            assert_eq!(*pixel, [0, 0, 254, 255]);
        }
    }
}
