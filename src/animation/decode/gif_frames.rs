//! Composites GIF frames from palette indices straight into one BGRA canvas,
//! the way `image`'s GIF decoder composites RGBA.
use anyhow::{Result, ensure};
use gif::{ColorOutput, DecodeOptions, Decoder, DisposalMethod};
use image::RgbaImage;

use super::area::Area;
use super::{Frame, MAX_CANVAS_BYTES, delay};

pub struct Frames<'a> {
    decoder: Decoder<&'a [u8]>,
    canvas: Area,
    /// The last frame emitted, as BGRA.
    pixels: Vec<u8>,
    indices: Vec<u8>,
    /// The pixels under the last frame, restored when it disposes to previous.
    saved: Vec<u8>,
    last: Option<(Area, DisposalMethod)>,
}

impl<'a> Frames<'a> {
    pub fn new(bytes: &'a [u8]) -> Result<Self> {
        let mut options = DecodeOptions::new();
        options.set_color_output(ColorOutput::Indexed);
        let decoder = options.read_info(bytes)?;
        let canvas = Area::canvas(decoder.width().into(), decoder.height().into());
        let len = canvas.width() * canvas.bottom * 4;
        ensure!(len as u64 <= MAX_CANVAS_BYTES, "GIF canvas is too large");
        Ok(Self {
            decoder,
            canvas,
            pixels: vec![0; len],
            indices: vec![],
            saved: vec![],
            last: None,
        })
    }

    fn advance(&mut self) -> Result<Option<Frame>> {
        let Some(info) = self.decoder.next_frame_info()? else {
            return Ok(None);
        };
        let (left, top, width) = (
            usize::from(info.left),
            usize::from(info.top),
            usize::from(info.width),
        );
        let area = Area::clipped(left, top, width, info.height.into(), self.canvas);
        let (dispose, transparent) = (info.dispose, info.transparent);
        let delay = delay(u32::from(info.delay) * 10);
        let colors = colors(self.decoder.palette()?, transparent);
        let stride = self.canvas.width();

        if let Some((last, method)) = self.last {
            match method {
                DisposalMethod::Background => {
                    last.rows(stride).for_each(|row| self.pixels[row].fill(0))
                }
                DisposalMethod::Previous => {
                    for (row, saved) in last
                        .rows(stride)
                        .zip(self.saved.chunks_exact(last.width() * 4))
                    {
                        self.pixels[row].copy_from_slice(saved);
                    }
                }
                DisposalMethod::Keep | DisposalMethod::Any => (),
            }
        }
        if dispose == DisposalMethod::Previous {
            self.saved.clear();
            for row in area.rows(stride) {
                self.saved.extend_from_slice(&self.pixels[row]);
            }
        }

        self.indices.resize(self.decoder.buffer_size(), 0);
        self.decoder.read_into_buffer(&mut self.indices)?;
        for (y, row) in (area.top..).zip(area.rows(stride)) {
            let start = (y - top) * width + area.left - left;
            let indices = &self.indices[start..start + area.width()];
            for (pixel, &index) in self.pixels[row]
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(indices)
            {
                let color = colors[usize::from(index)];
                if color[3] != 0 {
                    *pixel = color;
                }
            }
        }

        let dirty = match self.last.replace((area, dispose)) {
            None => self.canvas,
            Some((_, DisposalMethod::Keep | DisposalMethod::Any)) => area,
            Some((last, _)) => area.join(last),
        };
        let pixels = RgbaImage::from_raw(
            stride as u32,
            self.canvas.bottom as u32,
            self.pixels.clone(),
        )
        .expect("the canvas holds every pixel");
        Ok(Some(Frame {
            image: image::Frame::from_parts(pixels, 0, 0, delay),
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

/// BGRA for each palette index. Transparent and missing entries stay zero, so
/// the canvas shows through them.
fn colors(palette: &[u8], transparent: Option<u8>) -> [[u8; 4]; 256] {
    let mut colors = [[0; 4]; 256];
    for (color, &[r, g, b]) in colors.iter_mut().zip(palette.as_chunks::<3>().0) {
        *color = [b, g, r, 255];
    }
    if let Some(index) = transparent {
        colors[usize::from(index)] = [0; 4];
    }
    colors
}
