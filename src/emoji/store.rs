use std::collections::HashMap;
use std::sync::Arc;

use gpui_kit::*;
use swash::scale::ScaleContext;
use swash::shape::ShapeContext;

use super::font::EmojiFont;
use super::glyph::{Glyph, Metrics};

/// Emoji loaded so far, kept for the app's lifetime: a window shows few
/// distinct emoji, and keeping each image keeps its atlas tile.
struct Emoji {
    font: EmojiFont,
    shaper: ShapeContext,
    scaler: ScaleContext,
    glyphs: HashMap<String, Option<Entry>>,
}

struct Entry {
    glyph: Glyph,
    images: HashMap<(u32, u32), Arc<RenderImage>>,
}

impl Global for Emoji {}

/// Finds the emoji font off the main thread. Until it's found, emoji draw
/// as plain text.
pub fn init(cx: &mut App) {
    let font = cx.background_executor().spawn(async { EmojiFont::find() });
    cx.spawn(async move |cx| {
        let Some(font) = font.await else {
            return;
        };
        cx.update(|cx| {
            cx.set_global(Emoji {
                font,
                shaper: ShapeContext::new(),
                scaler: ScaleContext::new(),
                glyphs: HashMap::new(),
            });
            cx.refresh_windows();
        });
    })
    .detach();
}

/// `None` when the font isn't loaded or lacks this emoji.
pub fn metrics(emoji: &str, cx: &mut App) -> Option<Metrics> {
    Some(store(cx)?.entry(emoji)?.glyph.metrics)
}

/// The emoji drawn at `width` by `height` device pixels.
pub fn image(emoji: &str, width: u32, height: u32, cx: &mut App) -> Option<Arc<RenderImage>> {
    let entry = store(cx)?.entry(emoji)?;
    let image = entry.images.entry((width, height)).or_insert_with(|| {
        let pixels = entry.glyph.rasterize(width, height);
        Arc::new(RenderImage::new([image::Frame::new(pixels)]))
    });
    Some(image.clone())
}

fn store(cx: &mut App) -> Option<&mut Emoji> {
    cx.has_global::<Emoji>().then(|| cx.global_mut::<Emoji>())
}

impl Emoji {
    fn entry(&mut self, emoji: &str) -> Option<&mut Entry> {
        if !self.glyphs.contains_key(emoji) {
            let glyph = Glyph::load(
                self.font.as_ref(),
                &mut self.shaper,
                &mut self.scaler,
                emoji,
            );
            let entry = glyph.map(|glyph| Entry {
                glyph,
                images: HashMap::new(),
            });
            self.glyphs.insert(emoji.to_owned(), entry);
        }
        self.glyphs.get_mut(emoji)?.as_mut()
    }
}
