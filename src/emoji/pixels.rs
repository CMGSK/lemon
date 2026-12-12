use image::RgbaImage;

/// Straight-alpha BGRA, the layout `RenderImage` expects, from premultiplied
/// RGBA in 0..=1.
pub fn bgra(
    width: u32,
    height: u32,
    premultiplied: impl IntoIterator<Item = [f32; 4]>,
) -> RgbaImage {
    let mut bgra = RgbaImage::new(width, height);
    for (to, [r, g, b, a]) in bgra.pixels_mut().zip(premultiplied) {
        let a = a.clamp(0.0, 1.0);
        if a == 0.0 {
            continue;
        }
        let inv_a = 255.0 / a;
        let channel = |value: f32| (value * inv_a).round().clamp(0.0, 255.0) as u8;
        to.0 = [
            channel(b),
            channel(g),
            channel(r),
            (a * 255.0).round() as u8,
        ];
    }
    bgra
}

/// Straight-alpha BGRA from premultiplied 8-bit RGBA bytes (such as
/// `tiny_skia::Pixmap::data`), avoiding floating-point division on the hot
/// opaque/transparent pixels.
pub fn bgra_from_premultiplied_u8(width: u32, height: u32, premultiplied: &[u8]) -> RgbaImage {
    let mut bgra = RgbaImage::new(width, height);
    let (src_pixels, _) = premultiplied.as_chunks::<4>();
    let (dst_pixels, _) = bgra.as_flat_samples_mut().samples.as_chunks_mut::<4>();
    for (dst, &[r, g, b, a]) in dst_pixels.iter_mut().zip(src_pixels) {
        match a {
            0 => {}
            255 => *dst = [b, g, r, 255],
            _ => {
                let alpha = u32::from(a);
                let half = alpha >> 1;
                let unpremul = |v: u8| ((u32::from(v) * 255 + half) / alpha).min(255) as u8;
                *dst = [unpremul(b), unpremul(g), unpremul(r), a];
            }
        }
    }
    bgra
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn u8_unpremultiply_matches_float_reference() {
        let mut src = Vec::with_capacity(256 * 4);
        let mut floats = Vec::with_capacity(256);
        for a in 0u8..=255 {
            let r = (u32::from(a) * 3 / 4) as u8;
            let g = (u32::from(a) / 2) as u8;
            let b = a;
            src.extend_from_slice(&[r, g, b, a]);
            floats.push([
                f32::from(r) / 255.0,
                f32::from(g) / 255.0,
                f32::from(b) / 255.0,
                f32::from(a) / 255.0,
            ]);
        }
        let fast = bgra_from_premultiplied_u8(256, 1, &src);
        let reference = bgra(256, 1, floats);
        for x in 0..256 {
            let a = fast.get_pixel(x, 0).0;
            let b = reference.get_pixel(x, 0).0;
            for ch in 0..4 {
                assert!(
                    a[ch].abs_diff(b[ch]) <= 1,
                    "x={x} ch={ch}: fast={a:?} ref={b:?}"
                );
            }
        }
    }
}
