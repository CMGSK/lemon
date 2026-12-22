use gpui_kit::{Hsla, Rgba};

pub(super) type Bgra = [u8; 4];

pub(super) fn bgra(color: Hsla) -> Bgra {
    let rgba: Rgba = color.into();
    let to_u8 = |c: f32| (c.clamp(0., 1.) * 255.).round() as u8;
    [to_u8(rgba.b), to_u8(rgba.g), to_u8(rgba.r), to_u8(rgba.a)]
}

#[inline]
fn blend_over(dst: Bgra, src: Bgra) -> Bgra {
    let a = u32::from(src[3]);
    if a == 255 || dst[3] == 0 {
        return src;
    }
    if a == 0 {
        return dst;
    }
    let inv = 255 - a;
    let out_a = a + (u32::from(dst[3]) * inv + 127) / 255;
    if out_a == 0 {
        return [0, 0, 0, 0];
    }
    let ch = |s: u8, d: u8| -> u8 {
        let num = u32::from(s) * a + (u32::from(d) * u32::from(dst[3]) * inv + 127) / 255;
        ((num + out_a / 2) / out_a).min(255) as u8
    };
    [
        ch(src[0], dst[0]),
        ch(src[1], dst[1]),
        ch(src[2], dst[2]),
        out_a.min(255) as u8,
    ]
}

pub(super) struct Strip<'a> {
    pub pixels: &'a mut [u8],
    pub width: usize,
}

impl Strip<'_> {
    #[inline]
    pub fn fill(&mut self, at: (usize, usize), side: usize, color: Bgra) {
        for row in self.rows(at, side) {
            row.fill(color);
        }
    }

    #[inline]
    pub fn blend(&mut self, at: (usize, usize), side: usize, color: Bgra) {
        if color[3] == 255 {
            return self.fill(at, side, color);
        }
        for row in self.rows(at, side) {
            for pixel in row {
                *pixel = blend_over(*pixel, color);
            }
        }
    }

    #[inline]
    fn rows(&mut self, (x, y): (usize, usize), side: usize) -> impl Iterator<Item = &mut [Bgra]> {
        self.pixels
            .chunks_exact_mut(self.width * 4)
            .skip(y)
            .take(side)
            .map(move |row| &mut row.as_chunks_mut::<4>().0[x..x + side])
    }
}
