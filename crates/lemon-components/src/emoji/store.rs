use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use gpui_kit::*;
use swash::scale::ScaleContext;
use swash::shape::ShapeContext;

use super::font::EmojiFont;
use super::raster::{Glyph, Metrics};
use super::schedule_refresh;

/// Maximum distinct system-font emoji kept in memory (and GPU atlas tiles).
const MAX_GLYPHS: usize = 96;

/// Emoji loaded so far from the system color emoji font, loaded and rasterized
/// off the main thread with bounded eviction.
struct Emoji {
    font: Arc<EmojiFont>,
    metrics_epoch: u64,
    glyphs: HashMap<String, GlyphEntry>,
    order: VecDeque<String>,
}

enum GlyphEntry {
    Pending,
    Missing,
    Loaded {
        glyph: Arc<Glyph>,
        images: Vec<((u32, u32), Raster)>,
    },
}

enum Raster {
    Pending,
    Ready(Arc<RenderImage>),
}

impl Global for Emoji {}

struct FontRequested;
impl Global for FontRequested {}

/// Finds the emoji font off the main thread. Until it's found, emoji draw
/// as plain text.
pub fn init(cx: &mut App) {
    if cx.has_global::<FontRequested>() {
        return;
    }
    cx.set_global(FontRequested);
    let font = cx.background_executor().spawn(async { EmojiFont::find() });
    cx.spawn(async move |cx| {
        let Some(font) = font.await else {
            return;
        };
        cx.update(|cx| {
            cx.set_global(Emoji {
                font: Arc::new(font),
                metrics_epoch: 1,
                glyphs: HashMap::new(),
                order: VecDeque::new(),
            });
            schedule_refresh(cx);
        });
    })
    .detach();
}

/// Monotonically increases whenever the system emoji font or any glyph's
/// metrics become available.
pub fn metrics_epoch(cx: &App) -> u64 {
    cx.try_global::<Emoji>()
        .map_or(0, |emoji| emoji.metrics_epoch)
}

/// `None` when the font isn't loaded, lacks this emoji, or is still loading it
/// off the main thread.
pub fn metrics(emoji: &str, cx: &mut App) -> Option<Metrics> {
    metrics_internal(emoji, None, cx)
}

/// Like [`metrics`], but also pre-rasterizes the emoji at `em_px` device
/// pixels in the same background job when loading a cache miss.
pub fn metrics_for_size(emoji: &str, em_px: f32, cx: &mut App) -> Option<Metrics> {
    metrics_internal(emoji, Some(em_px), cx)
}

fn metrics_internal(emoji: &str, em_px: Option<f32>, cx: &mut App) -> Option<Metrics> {
    let Some(store) = cx.try_global::<Emoji>() else {
        init(cx);
        return None;
    };
    match store.glyphs.get(emoji) {
        Some(GlyphEntry::Loaded { glyph, .. }) => Some(glyph.metrics),
        Some(GlyphEntry::Pending | GlyphEntry::Missing) => None,
        None => {
            let font = store.font.clone();
            load_async(font, emoji, em_px, None, cx);
            None
        }
    }
}

/// The emoji drawn at `width` by `height` device pixels; rasterizes off the
/// main thread on a cache miss and refreshes once ready.
pub fn image(emoji: &str, width: u32, height: u32, cx: &mut App) -> Option<Arc<RenderImage>> {
    let size = (width.max(1), height.max(1));
    let Some(store) = cx.try_global::<Emoji>() else {
        init(cx);
        return None;
    };
    match store.glyphs.get(emoji) {
        Some(GlyphEntry::Loaded { glyph, images }) => {
            if let Some((_, raster)) = images.iter().find(|(s, _)| *s == size) {
                return match raster {
                    Raster::Ready(image) => Some(image.clone()),
                    Raster::Pending => None,
                };
            }
            let glyph = glyph.clone();
            rasterize_async(emoji, size, glyph, cx);
            None
        }
        Some(GlyphEntry::Pending | GlyphEntry::Missing) => None,
        None => {
            let font = store.font.clone();
            load_async(font, emoji, None, Some(size), cx);
            None
        }
    }
}

fn load_async(
    font: Arc<EmojiFont>,
    emoji: &str,
    em_px: Option<f32>,
    exact_size: Option<(u32, u32)>,
    cx: &mut App,
) {
    {
        let store = cx.global_mut::<Emoji>();
        store.glyphs.insert(emoji.to_owned(), GlyphEntry::Pending);
        store.order.push_back(emoji.to_owned());
    }
    let key = emoji.to_owned();
    let task = cx.background_executor().spawn(async move {
        let mut shaper = ShapeContext::new();
        let mut scaler = ScaleContext::new();
        let glyph = font.with_font(|face| Glyph::load(face, &mut shaper, &mut scaler, &key))?;
        let initial_size = exact_size.or_else(|| {
            let em_px = em_px?;
            let w = (glyph.metrics.width * em_px).round();
            let h = (glyph.metrics.height * em_px).round();
            (w >= 1.0 && h >= 1.0).then_some((w as u32, h as u32))
        });
        let pre_rendered = initial_size.map(|(w, h)| {
            let pixels = glyph.rasterize(w, h);
            (
                (w, h),
                Arc::new(RenderImage::new([image::Frame::new(pixels)])),
            )
        });
        Some((Arc::new(glyph), pre_rendered))
    });
    let emoji = emoji.to_owned();
    cx.spawn(async move |cx| {
        let loaded = task.await;
        cx.update(|cx| {
            let evicted = {
                if !cx.has_global::<Emoji>() {
                    if let Some((_, Some((_, image)))) = loaded {
                        cx.drop_image(image, None);
                    }
                    return;
                }
                let store = cx.global_mut::<Emoji>();
                match loaded {
                    Some((glyph, pre_rendered)) => {
                        let images = match pre_rendered {
                            Some((size, image)) => vec![(size, Raster::Ready(image))],
                            None => Vec::new(),
                        };
                        store
                            .glyphs
                            .insert(emoji, GlyphEntry::Loaded { glyph, images });
                        store.metrics_epoch = store.metrics_epoch.wrapping_add(1);
                    }
                    None => {
                        store.glyphs.insert(emoji, GlyphEntry::Missing);
                    }
                }
                evict_excess(store)
            };
            for image in evicted {
                cx.drop_image(image, None);
            }
            schedule_refresh(cx);
        });
    })
    .detach();
}

fn rasterize_async(emoji: &str, size: (u32, u32), glyph: Arc<Glyph>, cx: &mut App) {
    {
        let store = cx.global_mut::<Emoji>();
        let Some(GlyphEntry::Loaded { images, .. }) = store.glyphs.get_mut(emoji) else {
            return;
        };
        if images.iter().any(|(s, _)| *s == size) {
            return;
        }
        images.push((size, Raster::Pending));
    }
    let (width, height) = size;
    let task = cx.background_executor().spawn(async move {
        let pixels = glyph.rasterize(width, height);
        Arc::new(RenderImage::new([image::Frame::new(pixels)]))
    });
    let emoji = emoji.to_owned();
    cx.spawn(async move |cx| {
        let image = task.await;
        cx.update(|cx| {
            if !cx.has_global::<Emoji>() {
                cx.drop_image(image, None);
                return;
            }
            let store = cx.global_mut::<Emoji>();
            let Some(GlyphEntry::Loaded { images, .. }) = store.glyphs.get_mut(&emoji) else {
                cx.drop_image(image, None);
                return;
            };
            if let Some((_, slot)) = images.iter_mut().find(|(s, _)| *s == size) {
                *slot = Raster::Ready(image);
            } else {
                images.push((size, Raster::Ready(image)));
            }
            schedule_refresh(cx);
        });
    })
    .detach();
}

fn evict_excess(store: &mut Emoji) -> Vec<Arc<RenderImage>> {
    let mut dropped = Vec::new();
    while store.glyphs.len() > MAX_GLYPHS {
        let Some(oldest) = store.order.pop_front() else {
            break;
        };
        if matches!(store.glyphs.get(&oldest), Some(GlyphEntry::Pending)) {
            store.order.push_back(oldest);
            break;
        }
        if let Some(GlyphEntry::Loaded { images, .. }) = store.glyphs.remove(&oldest) {
            for (_, raster) in images {
                if let Raster::Ready(image) = raster {
                    dropped.push(image);
                }
            }
        }
    }
    dropped
}
