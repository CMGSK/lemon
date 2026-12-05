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
        let channel = |value: f32| (value / a * 255.0).round().clamp(0.0, 255.0) as u8;
        to.0 = [
            channel(b),
            channel(g),
            channel(r),
            (a * 255.0).round() as u8,
        ];
    }
    bgra
}
