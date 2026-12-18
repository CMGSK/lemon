//! A frame of our share as pixels, shrunk to a size we can afford.
//!
//! GPU `VAMemory` frames are downscaled and color-converted in hardware via
//! `vapostproc` on the owning `GstVaDisplay` so only the small preview image
//! crosses from VRAM to RAM; CPU frames (or fallback) convert in pure Rust.

use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use gstreamer_video::{self as gst_video, VideoFrameExt as _};
use image::{RgbImage, RgbaImage};

use super::screen_capture::{CapturedFrame, FrameData, PreviewFrame};
use super::types::Colorimetry;
use super::video::same_va_display;

/// Reusable preview pixel converter. Keeps a single hardware `vapostproc`
/// pipeline alive across frames so `SelfView` avoids rebuilding it at 30 fps.
#[derive(Default)]
pub struct PreviewConverter {
    gpu: Option<ActiveGpuPipeline>,
}

impl PreviewConverter {
    #[cfg(test)]
    pub fn uses_gpu(&self) -> bool {
        self.gpu.is_some()
    }

    /// B, G, R, A in memory, as GPUI draws it.
    pub fn bgra(&mut self, frame: &PreviewFrame, max_side: u32) -> Option<RgbaImage> {
        self.convert_4ch(frame.captured(), max_side, true)
    }

    /// R, G, B in memory, as JPEG encoders take it.
    pub fn rgb(&mut self, frame: &PreviewFrame, max_side: u32) -> Option<RgbImage> {
        let captured = frame.captured();
        let (out_w, out_h) = fit(captured.width, captured.height, max_side);
        if out_w == 0 || out_h == 0 || captured.width == 0 || captured.height == 0 {
            return None;
        }
        if let FrameData::Gpu { sample, va_context } = &captured.data
            && let Some(out) = self.scale_gpu(sample, va_context, out_w, out_h)
            && let Some(img) = sample_bgra_to_rgb(&out, out_w, out_h)
        {
            return Some(img);
        }
        convert_cpu_rgb(captured, out_w, out_h)
    }

    fn convert_4ch(
        &mut self,
        captured: &CapturedFrame,
        max_side: u32,
        blue_first: bool,
    ) -> Option<RgbaImage> {
        let (out_w, out_h) = fit(captured.width, captured.height, max_side);
        if out_w == 0 || out_h == 0 || captured.width == 0 || captured.height == 0 {
            return None;
        }
        if let FrameData::Gpu { sample, va_context } = &captured.data
            && let Some(out) = self.scale_gpu(sample, va_context, out_w, out_h)
            && let Some(img) = sample_bgra_to_4ch(&out, out_w, out_h, blue_first)
        {
            return Some(img);
        }
        convert_cpu_4ch(captured, out_w, out_h, blue_first)
    }

    fn scale_gpu(
        &mut self,
        sample: &gst::Sample,
        va_context: &gst::Context,
        out_w: u32,
        out_h: u32,
    ) -> Option<gst::Sample> {
        let in_caps = sample.caps()?;
        let reuse = self
            .gpu
            .as_ref()
            .is_some_and(|p| p.matches(va_context, in_caps, out_w, out_h));
        if !reuse {
            self.gpu = None;
            self.gpu = ActiveGpuPipeline::build(va_context, in_caps, out_w, out_h);
        }
        let active = self.gpu.as_ref()?;
        let buf = sample.buffer()?.copy();
        if active.appsrc.push_buffer(buf).is_err() {
            self.gpu = None;
            return None;
        }
        let out = active
            .appsink
            .try_pull_sample(gst::ClockTime::from_mseconds(500));
        if out.is_none() {
            self.gpu = None;
        }
        out
    }
}

struct ActiveGpuPipeline {
    va_context: gst::Context,
    in_caps: gst::Caps,
    out_w: u32,
    out_h: u32,
    pipeline: gst::Pipeline,
    appsrc: gst_app::AppSrc,
    appsink: gst_app::AppSink,
}

impl Drop for ActiveGpuPipeline {
    fn drop(&mut self) {
        let _ = self.pipeline.set_state(gst::State::Null);
    }
}

impl ActiveGpuPipeline {
    fn matches(
        &self,
        va_context: &gst::Context,
        in_caps: &gst::CapsRef,
        out_w: u32,
        out_h: u32,
    ) -> bool {
        self.out_w == out_w
            && self.out_h == out_h
            && self.in_caps.as_ref() == in_caps
            && same_va_display(Some(&self.va_context), Some(va_context))
    }

    fn build(
        va_context: &gst::Context,
        in_caps: &gst::CapsRef,
        out_w: u32,
        out_h: u32,
    ) -> Option<Self> {
        gst::init().ok()?;
        let vpp = gst::ElementFactory::make("vapostproc")
            .property("qos", false)
            .build()
            .ok()?;
        let in_caps_owned = in_caps.to_owned();
        let appsrc = gst_app::AppSrc::builder()
            .format(gst::Format::Time)
            .is_live(false)
            .caps(&in_caps_owned)
            .build();
        // Always output BGRA from vapostproc: Mesa's radeonsi VA-API driver
        // swaps bytes to ABGR when asked for RGBA, whereas BGRA is consistent
        // across drivers and matches GPUI's native layout directly.
        let sink_caps = gst::Caps::builder("video/x-raw")
            .field("format", "BGRA")
            .field("width", out_w as i32)
            .field("height", out_h as i32)
            .build();
        let appsink = gst_app::AppSink::builder()
            .caps(&sink_caps)
            .sync(false)
            .drop(false)
            .max_buffers(1)
            .build();

        let pipeline = gst::Pipeline::new();
        pipeline
            .add_many([appsrc.upcast_ref(), &vpp, appsink.upcast_ref()])
            .ok()?;
        gst::Element::link_many([appsrc.upcast_ref(), &vpp, appsink.upcast_ref()]).ok()?;
        pipeline.set_context(va_context);
        pipeline.set_state(gst::State::Playing).ok()?;

        Some(Self {
            va_context: va_context.clone(),
            in_caps: in_caps_owned,
            out_w,
            out_h,
            pipeline,
            appsrc,
            appsink,
        })
    }
}

fn sample_bgra_to_4ch(
    sample: &gst::Sample,
    out_w: u32,
    out_h: u32,
    blue_first: bool,
) -> Option<RgbaImage> {
    let info = gst_video::VideoInfo::from_caps(sample.caps()?).ok()?;
    let vf = gst_video::VideoFrameRef::from_buffer_ref_readable(sample.buffer()?, &info).ok()?;
    let src = vf.plane_data(0).ok()?;
    let stride = usize::try_from(vf.plane_stride()[0]).ok()?;
    let row_bytes = (out_w as usize).checked_mul(4)?;
    let total = row_bytes.checked_mul(out_h as usize)?;
    if blue_first && stride == row_bytes {
        return RgbaImage::from_raw(out_w, out_h, src.get(..total)?.to_vec());
    }
    let mut dst = Vec::with_capacity(total);
    for row in 0..out_h as usize {
        let start = row * stride;
        let line = src.get(start..start + row_bytes)?;
        if blue_first {
            dst.extend_from_slice(line);
        } else {
            for px in line.as_chunks::<4>().0 {
                dst.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
            }
        }
    }
    RgbaImage::from_raw(out_w, out_h, dst)
}

fn sample_bgra_to_rgb(sample: &gst::Sample, out_w: u32, out_h: u32) -> Option<RgbImage> {
    let info = gst_video::VideoInfo::from_caps(sample.caps()?).ok()?;
    let vf = gst_video::VideoFrameRef::from_buffer_ref_readable(sample.buffer()?, &info).ok()?;
    let src = vf.plane_data(0).ok()?;
    let stride = usize::try_from(vf.plane_stride()[0]).ok()?;
    let row_bytes = (out_w as usize).checked_mul(4)?;
    let mut dst = Vec::with_capacity((out_w as usize) * (out_h as usize) * 3);
    for row in 0..out_h as usize {
        let start = row * stride;
        let line = src.get(start..start + row_bytes)?;
        for px in line.as_chunks::<4>().0 {
            dst.extend_from_slice(&[px[2], px[1], px[0]]);
        }
    }
    RgbImage::from_raw(out_w, out_h, dst)
}

struct Nv12View<'a> {
    width: usize,
    height: usize,
    y: &'a [u8],
    stride_y: usize,
    uv: &'a [u8],
    stride_uv: usize,
    colorimetry: Colorimetry,
}

/// Read back a VA frame only when the hardware encoder has failed.
pub(super) fn packed_nv12(frame: &CapturedFrame) -> Option<Vec<u8>> {
    with_cpu_nv12(frame, |view| {
        let mut bytes = Vec::new();
        for (plane, stride, width, rows) in [
            (view.y, view.stride_y, view.width, view.height),
            (
                view.uv,
                view.stride_uv,
                view.width.next_multiple_of(2),
                view.height.div_ceil(2),
            ),
        ] {
            if stride < width || width == 0 {
                return None;
            }
            for row in plane.chunks_exact(stride).take(rows) {
                bytes.extend_from_slice(&row[..width]);
            }
        }
        Some(bytes)
    })
}

fn with_cpu_nv12<T>(
    captured: &CapturedFrame,
    f: impl FnOnce(Nv12View<'_>) -> Option<T>,
) -> Option<T> {
    let (w, h) = (captured.width as usize, captured.height as usize);
    match &captured.data {
        FrameData::Cpu(nv12) => {
            let stride_uv = (captured.width.div_ceil(2) * 2) as usize;
            let y_len = w.checked_mul(h)?;
            let uv_len = stride_uv.checked_mul(h.div_ceil(2))?;
            if nv12.len() < y_len + uv_len {
                return None;
            }
            f(Nv12View {
                width: w,
                height: h,
                y: &nv12[..y_len],
                stride_y: w,
                uv: &nv12[y_len..y_len + uv_len],
                stride_uv,
                colorimetry: Colorimetry::BT601_LIMITED,
            })
        }
        FrameData::Gpu { sample, .. } => {
            let info = gst_video::VideoInfo::from_caps(sample.caps()?).ok()?;
            let vf =
                gst_video::VideoFrameRef::from_buffer_ref_readable(sample.buffer()?, &info).ok()?;
            if vf.format() != gst_video::VideoFormat::Nv12 || vf.n_planes() < 2 {
                return None;
            }
            let stride_y = usize::try_from(vf.plane_stride()[0]).ok()?;
            let stride_uv = usize::try_from(vf.plane_stride()[1]).ok()?;
            let y = vf.plane_data(0).ok()?;
            let uv = vf.plane_data(1).ok()?;
            if y.len() < stride_y.checked_mul(h)?
                || uv.len() < stride_uv.checked_mul(h.div_ceil(2))?
            {
                return None;
            }
            f(Nv12View {
                width: w,
                height: h,
                y,
                stride_y,
                uv,
                stride_uv,
                colorimetry: Colorimetry::default_for_height(captured.height),
            })
        }
    }
}

fn convert_cpu_4ch(
    captured: &CapturedFrame,
    out_w: u32,
    out_h: u32,
    blue_first: bool,
) -> Option<RgbaImage> {
    with_cpu_nv12(captured, |src| {
        let mut pixels = RgbaImage::new(out_w, out_h);
        let raw: &mut [u8] = pixels.as_mut();
        scale_nv12(&src, out_w as usize, out_h as usize, |dy, dx, r, g, b| {
            let offset = (dy * out_w as usize + dx) * 4;
            if blue_first {
                raw[offset] = b;
                raw[offset + 1] = g;
                raw[offset + 2] = r;
            } else {
                raw[offset] = r;
                raw[offset + 1] = g;
                raw[offset + 2] = b;
            }
            raw[offset + 3] = 255;
        });
        Some(pixels)
    })
}

fn convert_cpu_rgb(captured: &CapturedFrame, out_w: u32, out_h: u32) -> Option<RgbImage> {
    with_cpu_nv12(captured, |src| {
        let mut pixels = RgbImage::new(out_w, out_h);
        let raw: &mut [u8] = pixels.as_mut();
        scale_nv12(&src, out_w as usize, out_h as usize, |dy, dx, r, g, b| {
            let offset = (dy * out_w as usize + dx) * 3;
            raw[offset] = r;
            raw[offset + 1] = g;
            raw[offset + 2] = b;
        });
        Some(pixels)
    })
}

fn scale_nv12(
    src: &Nv12View<'_>,
    out_w: usize,
    out_h: usize,
    mut write_px: impl FnMut(usize, usize, u8, u8, u8),
) {
    let [y_off_f, y_scale_f, rv_f, gu_f, gv_f, bu_f] = src.colorimetry.yuv_to_rgb_coeffs();
    let y_off = (y_off_f * 255.0).round() as i32;
    let y_scale = (y_scale_f * 256.0).round() as i32;
    let rv = (rv_f * 256.0).round() as i32;
    let gu = (gu_f * 256.0).round() as i32;
    let gv = (gv_f * 256.0).round() as i32;
    let bu = (bu_f * 256.0).round() as i32;
    let x_map: Vec<usize> = (0..out_w).map(|x| (x * src.width) / out_w).collect();

    for dy in 0..out_h {
        let sy = (dy * src.height) / out_h;
        let y_row = &src.y[sy * src.stride_y..sy * src.stride_y + src.width];
        let uv_start = (sy / 2) * src.stride_uv;
        let uv_row = &src.uv[uv_start..uv_start + src.stride_uv];
        let max_uv = uv_row.len().saturating_sub(2);
        for (dx, &sx) in x_map.iter().enumerate() {
            let y = (i32::from(y_row[sx]) - y_off).max(0) * y_scale;
            let uv_idx = ((sx / 2) * 2).min(max_uv);
            let u = i32::from(uv_row[uv_idx]) - 128;
            let v = i32::from(uv_row[uv_idx + 1]) - 128;
            let r = ((y + rv * v + 128) >> 8).clamp(0, 255) as u8;
            let g = ((y - gu * u - gv * v + 128) >> 8).clamp(0, 255) as u8;
            let b = ((y + bu * u + 128) >> 8).clamp(0, 255) as u8;
            write_px(dy, dx, r, g, b);
        }
    }
}

/// `width` x `height` shrunk to have no side over `max_side`, keeping its
/// aspect ratio. Never enlarged.
fn fit(width: u32, height: u32, max_side: u32) -> (u32, u32) {
    let longest = width.max(height);
    if longest <= max_side {
        return (width, height);
    }
    let shrink = |side: u32| ((side as u64 * max_side as u64 / longest as u64) as u32).max(1);
    (shrink(width), shrink(height))
}

#[cfg(test)]
pub(super) mod tests {
    use std::sync::Arc;

    use super::*;

    /// A frame of one color (BT.601 limited-range NV12).
    pub(in crate::voice) fn frame(width: u32, height: u32, rgb: [u8; 3]) -> PreviewFrame {
        let (r, g, b) = (i32::from(rgb[0]), i32::from(rgb[1]), i32::from(rgb[2]));
        let y_val = (((66 * r + 129 * g + 25 * b + 128) >> 8) + 16).clamp(16, 235) as u8;
        let u_val = (((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128).clamp(16, 240) as u8;
        let v_val = (((112 * r - 94 * g - 18 * b + 128) >> 8) + 128).clamp(16, 240) as u8;
        let y_len = (width * height) as usize;
        let stride_uv = width.div_ceil(2) * 2;
        let uv_len = (stride_uv * height.div_ceil(2)) as usize;
        let mut nv12 = vec![y_val; y_len + uv_len];
        for pair in nv12[y_len..].as_chunks_mut::<2>().0 {
            pair[0] = u_val;
            pair[1] = v_val;
        }
        PreviewFrame::from_captured(Arc::new(CapturedFrame {
            width,
            height,
            data: FrameData::Cpu(bytes::Bytes::from(nv12)),
        }))
    }

    fn is_red([r, g, b]: [u8; 3]) -> bool {
        r > 180 && g < 70 && b < 70
    }

    #[test]
    fn shrinks_the_longest_side_keeping_the_aspect_ratio() {
        let red = [220, 30, 30];
        let mut conv = PreviewConverter::default();
        assert_eq!(
            conv.rgb(&frame(1920, 1080, red), 960).unwrap().dimensions(),
            (960, 540)
        );
        assert_eq!(
            conv.rgb(&frame(1000, 2000, red), 640).unwrap().dimensions(),
            (320, 640)
        );
        assert_eq!(
            conv.rgb(&frame(320, 200, red), 640).unwrap().dimensions(),
            (320, 200)
        );
    }

    #[test]
    fn lays_the_colors_out_in_either_order() {
        let red = frame(64, 36, [220, 30, 30]);
        let mut conv = PreviewConverter::default();
        let [r, g, b] = conv.rgb(&red, 64).unwrap().get_pixel(32, 18).0;
        assert!(is_red([r, g, b]), "{r} {g} {b}");
        let [b, g, r, _] = conv.bgra(&red, 64).unwrap().get_pixel(32, 18).0;
        assert!(is_red([r, g, b]), "{r} {g} {b}");
    }
}
