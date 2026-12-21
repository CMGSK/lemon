use image::imageops::{self, FilterType};
use image::{Rgba32FImage, RgbaImage};
use swash::FontRef;
use swash::scale::{ScaleContext, StrikeWith};
use swash::shape::ShapeContext;

use super::pixels;

/// Where an emoji's bitmap sits, in ems of the size it's drawn at, so it
/// lines up like a fallback-font glyph does in the browser.
#[derive(Clone, Copy, Debug)]
pub struct Metrics {
    pub advance: f32,
    /// Bitmap offset from the pen position.
    pub left: f32,
    /// Bitmap top above the baseline.
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

/// One emoji from the font's largest color bitmap strike.
pub struct Glyph {
    pub metrics: Metrics,
    pixels: RgbaImage,
}

impl Glyph {
    pub fn load(
        font: FontRef,
        shaper: &mut ShapeContext,
        scaler: &mut ScaleContext,
        emoji: &str,
    ) -> Option<Self> {
        let id = single_glyph(font, shaper, emoji)?;
        let ppem = f32::from(font.color_strikes().find_by_largest_ppem(id)?.ppem());
        let image = scaler
            .builder(font)
            .build()
            .scale_color_bitmap(id, StrikeWith::LargestSize)?;
        let placement = image.placement;
        let pixels = RgbaImage::from_raw(placement.width, placement.height, image.data)?;
        let metrics = Metrics {
            advance: font.glyph_metrics(&[]).scale(1.0).advance_width(id),
            left: placement.left as f32 / ppem,
            top: placement.top as f32 / ppem,
            width: placement.width as f32 / ppem,
            height: placement.height as f32 / ppem,
        };
        Some(Self { metrics, pixels })
    }

    /// Straight-alpha BGRA pixels, the layout `RenderImage` expects. Resizes
    /// with premultiplied alpha so the transparent edge doesn't darken it.
    pub fn rasterize(&self, width: u32, height: u32) -> RgbaImage {
        let width = width.max(1);
        let height = height.max(1);
        let (src_w, src_h) = self.pixels.dimensions();
        let mut premultiplied_buf = Vec::with_capacity((src_w * src_h * 4) as usize);
        let (src_pixels, _) = self.pixels.as_raw().as_chunks::<4>();
        const INV_255: f32 = 1.0 / 255.0;
        for &[r, g, b, a] in src_pixels {
            if a == 0 {
                premultiplied_buf.extend_from_slice(&[0.0, 0.0, 0.0, 0.0]);
            } else if a == 255 {
                premultiplied_buf.extend_from_slice(&[
                    f32::from(r) * INV_255,
                    f32::from(g) * INV_255,
                    f32::from(b) * INV_255,
                    1.0,
                ]);
            } else {
                let af = f32::from(a) * INV_255;
                let scale = af * INV_255;
                premultiplied_buf.extend_from_slice(&[
                    f32::from(r) * scale,
                    f32::from(g) * scale,
                    f32::from(b) * scale,
                    af,
                ]);
            }
        }
        let premultiplied = Rgba32FImage::from_raw(src_w, src_h, premultiplied_buf)
            .expect("premultiplied buffer matches source dimensions");
        let resized = imageops::resize(&premultiplied, width, height, FilterType::CatmullRom);
        pixels::bgra(width, height, resized.pixels().map(|pixel| pixel.0))
    }
}

/// Flags, skin tones, keycaps, and ZWJ sequences shape to one ligature
/// glyph; a sequence the font lacks shapes to several. The font maps no
/// variation selector, which would split a keycap, so drop it as browsers do.
fn single_glyph(font: FontRef, shaper: &mut ShapeContext, emoji: &str) -> Option<u16> {
    let mut shaper = shaper.builder(font).build();
    shaper.add_str(&emoji.replace('\u{FE0F}', ""));
    let mut glyphs = Vec::new();
    shaper.shape_with(|cluster| glyphs.extend(cluster.glyphs.iter().map(|glyph| glyph.id)));
    match glyphs[..] {
        [id] if id != 0 => Some(id),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::emoji::font::EmojiFont;

    fn load(font: &EmojiFont, emoji: &str) -> Option<Glyph> {
        font.with_font(|face| {
            Glyph::load(
                face,
                &mut ShapeContext::new(),
                &mut ScaleContext::new(),
                emoji,
            )
        })
    }

    #[test]
    fn loads_emoji_sequences_from_the_system_font() {
        let Some(font) = EmojiFont::find() else {
            eprintln!("Noto Color Emoji isn't installed; skipping");
            return;
        };
        for emoji in [
            "😳",
            "💻",
            "🇯🇵",
            "👍🏽",
            "❤\u{FE0F}",
            "☺\u{FE0F}",
            "👨\u{200D}👩\u{200D}👧",
            "🏳\u{FE0F}\u{200D}🌈",
            "1\u{FE0F}\u{20E3}",
        ] {
            let glyph = load(&font, emoji).unwrap_or_else(|| panic!("{emoji:?} didn't load"));
            let metrics = glyph.metrics;
            assert!(
                (1.0..1.5).contains(&metrics.advance),
                "{emoji:?} {metrics:?}"
            );
            assert!(
                metrics.top > 0.5 && metrics.top < metrics.height,
                "{emoji:?} {metrics:?}"
            );
        }
        assert!(load(&font, "a").is_none());
    }

    #[test]
    fn rasterizes_in_color_with_a_clear_corner() {
        let Some(font) = EmojiFont::find() else {
            eprintln!("Noto Color Emoji isn't installed; skipping");
            return;
        };
        let bgra = load(&font, "😳").unwrap().rasterize(20, 19);
        assert_eq!(bgra.dimensions(), (20, 19));
        let [b, g, r, a] = bgra.get_pixel(10, 3).0;
        assert!(
            r > 200 && g > 150 && b < 100 && a == 255,
            "{:?}",
            [b, g, r, a]
        );
        assert_eq!(bgra.get_pixel(0, 0).0[3], 0);
    }
}
