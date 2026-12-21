//! A screen that scrolls like a page of text, producing tightly-packed NV12
//! frames so every frame changes and the encoder sees realistic desktop detail.

const SCROLL: usize = 6;

pub struct ScrollingPage {
    pub width: usize,
    pub height: usize,
    luma: Vec<u8>,
    chroma: Vec<u8>,
    offset: usize,
}

impl ScrollingPage {
    pub fn new(width: u32, height: u32) -> Self {
        let (width, height) = (width as usize, height as usize);
        let page = height * 2;
        let mut luma = vec![235u8; width * page];
        let mut random = 0x2545_f491_4f6c_dd1du64;
        let mut next = move || {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            random
        };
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
        let mut chroma = vec![128u8; width * chroma_page];
        for _ in 0..page / 60 {
            let max_w = (chroma_width - 1).clamp(2, 240);
            let max_h = (chroma_page - 1).clamp(2, 140);
            let w = (40 + next() as usize % 200).min(max_w);
            let h = (20 + next() as usize % 120).min(max_h);
            let x = next() as usize % (chroma_width - w).max(1);
            let y = next() as usize % (chroma_page - h).max(1);
            let (u, v) = (next() as u8, next() as u8);
            for row in y..y + h {
                let row_off = row * width;
                for col in x..x + w {
                    chroma[row_off + col * 2] = u;
                    chroma[row_off + col * 2 + 1] = v;
                }
            }
        }
        Self {
            width,
            height,
            luma,
            chroma,
            offset: 0,
        }
    }

    pub fn next_frame(&mut self) -> Vec<u8> {
        let y_len = self.width * self.height;
        let uv_len = self.width * (self.height / 2);
        let mut nv12 = vec![0u8; y_len + uv_len];
        let (y_dst, uv_dst) = nv12.split_at_mut(y_len);
        let page = self.height * 2;
        copy_rows(&self.luma, self.width, page, self.offset, y_dst);
        copy_rows(&self.chroma, self.width, page / 2, self.offset / 2, uv_dst);
        self.offset = (self.offset + SCROLL) % page;
        nv12
    }
}

fn copy_rows(from: &[u8], width: usize, rows: usize, first: usize, to: &mut [u8]) {
    for (row, line) in to.chunks_exact_mut(width).enumerate() {
        let source = (first + row) % rows * width;
        line.copy_from_slice(&from[source..source + width]);
    }
}
