//! A screen that scrolls like a page of text, so every frame changes and the
//! encoder sees detail like a real desktop's instead of flat bands.

use livekit::webrtc::prelude::I420Buffer;
use livekit::webrtc::video_source::VideoResolution;

/// Pixels the page moves each frame: a steady 360 a second at 60 fps.
const SCROLL: usize = 6;

/// A page twice the frame's height, cut into frames as it scrolls.
pub struct ScrollingPage {
    width: usize,
    height: usize,
    luma: Vec<u8>,
    /// Each chroma plane at half size.
    blue: Vec<u8>,
    red: Vec<u8>,
    offset: usize,
}

impl ScrollingPage {
    pub fn new(size: &VideoResolution) -> Self {
        let (width, height) = (size.width as usize, size.height as usize);
        let page = height * 2;
        let mut luma = vec![235u8; width * page];
        let mut random = 0x2545_f491_4f6c_dd1du64;
        let mut next = move || {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            random
        };
        // Lines of glyph-sized marks with ragged ends, like paragraphs.
        for line in (0..page).step_by(22) {
            let end = width / 8 + (next() as usize % (width * 7 / 8));
            let mut x = 24;
            while x < end.min(width - 16) {
                let glyph = 6 + (next() % 5) as usize;
                let bits = next();
                for dy in 4..18 {
                    let row = (line + dy).min(page - 1);
                    for dx in 0..glyph {
                        if bits >> ((dy * glyph + dx) % 64) & 1 == 1 {
                            luma[row * width + x + dx] = 30;
                        }
                    }
                }
                x += glyph + if next() % 7 == 0 { 8 } else { 2 };
            }
        }
        let (chroma_width, chroma_page) = (width / 2, page / 2);
        let mut blue = vec![128u8; chroma_width * chroma_page];
        let mut red = vec![128u8; chroma_width * chroma_page];
        // Coloured panels, like images and buttons on the page.
        for _ in 0..page / 60 {
            let (w, h) = (40 + next() as usize % 200, 20 + next() as usize % 120);
            let x = next() as usize % (chroma_width - w);
            let y = next() as usize % (chroma_page - h);
            let (u, v) = (next() as u8, next() as u8);
            for row in y..y + h {
                blue[row * chroma_width + x..row * chroma_width + x + w].fill(u);
                red[row * chroma_width + x..row * chroma_width + x + w].fill(v);
            }
        }
        Self {
            width,
            height,
            luma,
            blue,
            red,
            offset: 0,
        }
    }

    /// The next frame, scrolled down from the last.
    pub fn next_frame(&mut self) -> I420Buffer {
        let mut buffer = I420Buffer::new(self.width as u32, self.height as u32);
        let (stride_y, stride_u, stride_v) = buffer.strides();
        let (y, u, v) = buffer.data_mut();
        let page = self.height * 2;
        copy_rows(
            &self.luma,
            self.width,
            page,
            self.offset,
            y,
            stride_y as usize,
        );
        let half = self.width / 2;
        copy_rows(
            &self.blue,
            half,
            page / 2,
            self.offset / 2,
            u,
            stride_u as usize,
        );
        copy_rows(
            &self.red,
            half,
            page / 2,
            self.offset / 2,
            v,
            stride_v as usize,
        );
        self.offset = (self.offset + SCROLL) % page;
        buffer
    }
}

/// Copies `to.len() / stride` rows of `from`, starting at row `first` and
/// wrapping around the end of the page.
fn copy_rows(from: &[u8], width: usize, rows: usize, first: usize, to: &mut [u8], stride: usize) {
    for (row, line) in to.chunks_mut(stride).enumerate() {
        let source = (first + row) % rows * width;
        line[..width].copy_from_slice(&from[source..source + width]);
    }
}
