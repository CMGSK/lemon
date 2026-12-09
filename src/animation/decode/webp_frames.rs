//! Plays WebP through libwebp's animation decoder, which composites BGRA
//! about three times faster than image-webp.
use std::marker::PhantomData;
use std::ptr::{NonNull, null_mut};

use anyhow::{Context as _, Result, bail, ensure};
use image::RgbaImage;
use libwebp_sys::{
    WEBP_CSP_MODE, WebPAnimDecoder, WebPAnimDecoderDelete, WebPAnimDecoderGetDemuxer,
    WebPAnimDecoderGetInfo, WebPAnimDecoderGetNext, WebPAnimDecoderHasMoreFrames,
    WebPAnimDecoderNew, WebPAnimDecoderOptions, WebPAnimDecoderOptionsInit, WebPAnimInfo, WebPData,
    WebPDemuxGetFrame, WebPDemuxReleaseIterator, WebPIterator, WebPMuxAnimDispose,
};

use super::area::Area;
use super::{Frame, MAX_CANVAS_BYTES, delay};

pub struct Frames<'a> {
    decoder: NonNull<WebPAnimDecoder>,
    /// The decoder reads the file in place.
    bytes: PhantomData<&'a [u8]>,
    canvas: Area,
    index: i32,
    /// When the last frame ended, in milliseconds from the start.
    elapsed: i32,
    /// The last frame's area and whether it clears that area for the next frame.
    last: Option<(Area, bool)>,
}

impl<'a> Frames<'a> {
    pub fn new(bytes: &'a [u8]) -> Result<Self> {
        // SAFETY: the options are initialized before use, the data outlives
        // the decoder through `PhantomData`, and `info` is written in full.
        unsafe {
            let mut options = std::mem::zeroed::<WebPAnimDecoderOptions>();
            ensure!(
                WebPAnimDecoderOptionsInit(&mut options) != 0,
                "libwebp version mismatch"
            );
            options.color_mode = WEBP_CSP_MODE::MODE_BGRA;
            let data = WebPData {
                bytes: bytes.as_ptr(),
                size: bytes.len(),
            };
            let decoder =
                NonNull::new(WebPAnimDecoderNew(&data, &options)).context("invalid WebP")?;
            let mut frames = Self {
                decoder,
                bytes: PhantomData,
                canvas: Area::canvas(0, 0),
                index: 0,
                elapsed: 0,
                last: None,
            };
            let mut info = std::mem::zeroed::<WebPAnimInfo>();
            ensure!(
                WebPAnimDecoderGetInfo(decoder.as_ptr(), &mut info) != 0,
                "invalid WebP"
            );
            let canvas = Area::canvas(info.canvas_width as usize, info.canvas_height as usize);
            ensure!(
                (canvas.width() * canvas.bottom * 4) as u64 <= MAX_CANVAS_BYTES,
                "WebP canvas is too large"
            );
            frames.canvas = canvas;
            Ok(frames)
        }
    }

    /// The area frame `index` (from 1) draws, and whether it clears that
    /// area afterwards.
    fn area(&self, index: i32) -> Option<(Area, bool)> {
        // SAFETY: the demuxer lives as long as the decoder, and the iterator
        // is released after its fields are read.
        unsafe {
            let demuxer = WebPAnimDecoderGetDemuxer(self.decoder.as_ptr());
            let mut frame = std::mem::zeroed::<WebPIterator>();
            if WebPDemuxGetFrame(demuxer, index, &mut frame) == 0 {
                return None;
            }
            let at = |value: i32| value.max(0) as usize;
            let area = Area::clipped(
                at(frame.x_offset),
                at(frame.y_offset),
                at(frame.width),
                at(frame.height),
                self.canvas,
            );
            let clears = frame.dispose_method == WebPMuxAnimDispose::WEBP_MUX_DISPOSE_BACKGROUND;
            WebPDemuxReleaseIterator(&mut frame);
            Some((area, clears))
        }
    }

    fn advance(&mut self) -> Result<Option<Frame>> {
        let (mut pixels, mut timestamp) = (null_mut(), 0);
        // SAFETY: on success libwebp points `pixels` at its BGRA canvas,
        // which stays valid until the next call on this decoder.
        let pixels = unsafe {
            if WebPAnimDecoderHasMoreFrames(self.decoder.as_ptr()) == 0 {
                return Ok(None);
            }
            if WebPAnimDecoderGetNext(self.decoder.as_ptr(), &mut pixels, &mut timestamp) == 0 {
                bail!("WebP frame failed to decode");
            }
            std::slice::from_raw_parts(pixels, self.canvas.width() * self.canvas.bottom * 4)
                .to_vec()
        };
        let ms = timestamp - std::mem::replace(&mut self.elapsed, timestamp);
        self.index += 1;
        let area = self.area(self.index);
        let dirty = match (self.last, area) {
            (Some((last, true)), Some((area, _))) => area.join(last),
            (Some(_), Some((area, _))) => area,
            _ => self.canvas,
        };
        self.last = area;
        let pixels = RgbaImage::from_raw(
            self.canvas.width() as u32,
            self.canvas.bottom as u32,
            pixels,
        )
        .expect("the canvas holds every pixel");
        Ok(Some(Frame {
            image: image::Frame::from_parts(pixels, 0, 0, delay(ms.max(0) as u32)),
            dirty: dirty.bounds(),
        }))
    }
}

impl Iterator for Frames<'_> {
    type Item = Result<Frame>;

    fn next(&mut self) -> Option<Self::Item> {
        self.advance().transpose()
    }
}

impl Drop for Frames<'_> {
    fn drop(&mut self) {
        // SAFETY: the decoder came from `WebPAnimDecoderNew` and is deleted once.
        unsafe { WebPAnimDecoderDelete(self.decoder.as_ptr()) }
    }
}
