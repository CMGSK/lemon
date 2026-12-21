//! Message emoji, which Fluxer draws as SVG images from its static CDN
//! rather than with the system font.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use futures::AsyncReadExt as _;
use gpui_kit::http_client::{AsyncBody, HttpClient};
use gpui_kit::{App, Global, RenderImage};
use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg::{Options, Tree};

use super::pixels;
use super::schedule_refresh;
use super::segment::codepoints;

/// `TWEMOJI_VERSION` in Fluxer's `EmojiUtils.ts`.
const VERSION: u32 = 2;

/// Maximum distinct CDN emoji kept in memory (and GPU atlas tiles).
const MAX_ENTRIES: usize = 512;

pub enum Svg {
    Loading,
    Ready(Arc<RenderImage>),
    /// No CDN, or it has no image for this emoji.
    Missing,
}

#[derive(Default)]
struct Cdn {
    base: Option<Arc<str>>,
    epoch: u64,
    trees: HashMap<String, Fetch>,
    /// Per-emoji rasterized sizes; an emoji typically appears at 1–2 pixel sizes.
    images: HashMap<String, Vec<(u32, Raster)>>,
    order: VecDeque<String>,
}

enum Fetch {
    Pending,
    Done(Option<Arc<Tree>>),
}

enum Raster {
    Pending,
    Ready(Arc<RenderImage>),
}

impl Global for Cdn {}

/// The instance's static CDN, from `.well-known/fluxer`.
pub fn set_cdn(base: Option<&str>, cx: &mut App) {
    let base = base.map(|base| Arc::from(base.trim_end_matches('/')));
    let next_epoch = if let Some(cdn) = cx.try_global::<Cdn>() {
        if cdn.base == base {
            return;
        }
        cdn.epoch.wrapping_add(1)
    } else {
        1
    };
    let old_images: Vec<Arc<RenderImage>> = if cx.has_global::<Cdn>() {
        cx.global_mut::<Cdn>()
            .images
            .drain()
            .flat_map(|(_, sizes)| sizes)
            .filter_map(|(_, raster)| match raster {
                Raster::Ready(image) => Some(image),
                Raster::Pending => None,
            })
            .collect()
    } else {
        Vec::new()
    };
    for image in old_images {
        cx.drop_image(image, None);
    }
    cx.set_global(Cdn {
        base,
        epoch: next_epoch,
        ..Cdn::default()
    });
    schedule_refresh(cx);
}

/// The emoji drawn in a `side` by `side` device-pixel square; fetches and
/// rasterizes off the main thread, coalescing redraws once ready.
pub fn image(emoji: &str, side: u32, cx: &mut App) -> Svg {
    let side = side.max(1);
    let Some(cdn) = cx.try_global::<Cdn>() else {
        return Svg::Missing;
    };
    let Some(base) = cdn.base.clone() else {
        return Svg::Missing;
    };
    let epoch = cdn.epoch;

    if let Some(sizes) = cdn.images.get(emoji)
        && let Some((_, raster)) = sizes.iter().find(|(s, _)| *s == side)
    {
        return match raster {
            Raster::Ready(image) => Svg::Ready(image.clone()),
            Raster::Pending => Svg::Loading,
        };
    }

    match cdn.trees.get(emoji) {
        Some(Fetch::Done(Some(tree))) => {
            let tree = tree.clone();
            rasterize_async(emoji, side, epoch, tree, cx);
            Svg::Loading
        }
        Some(Fetch::Done(None)) => Svg::Missing,
        Some(Fetch::Pending) => Svg::Loading,
        None => {
            fetch(&base, epoch, emoji, side, cx);
            Svg::Loading
        }
    }
}

fn fetch(base: &str, epoch: u64, emoji: &str, side: u32, cx: &mut App) {
    {
        let cdn = cx.global_mut::<Cdn>();
        cdn.trees.insert(emoji.to_owned(), Fetch::Pending);
        cdn.order.push_back(emoji.to_owned());
        cdn.images
            .entry(emoji.to_owned())
            .or_default()
            .push((side, Raster::Pending));
    }
    let url = format!("{base}/emoji/{}.svg?v={VERSION}", codepoints(emoji));
    let client = cx.http_client();
    let task = cx.background_executor().spawn(async move {
        let tree = load(client, &url).await.map(Arc::new);
        let rendered = tree
            .as_ref()
            .map(|tree| Arc::new(RenderImage::new([image::Frame::new(render(tree, side))])));
        (tree, rendered)
    });
    let emoji = emoji.to_owned();
    cx.spawn(async move |cx| {
        let (tree, rendered) = task.await;
        cx.update(|cx| {
            let evicted = {
                if !cx.has_global::<Cdn>() {
                    return;
                }
                let cdn = cx.global_mut::<Cdn>();
                if cdn.epoch != epoch {
                    return;
                }
                cdn.trees.insert(emoji.clone(), Fetch::Done(tree));
                if let Some(image) = rendered {
                    set_raster(cdn, &emoji, side, image);
                } else if let Some(sizes) = cdn.images.get_mut(&emoji) {
                    sizes.retain(|(s, _)| *s != side);
                    if sizes.is_empty() {
                        cdn.images.remove(&emoji);
                    }
                }
                evict_excess(cdn)
            };
            for image in evicted {
                cx.drop_image(image, None);
            }
            schedule_refresh(cx);
        });
    })
    .detach();
}

fn rasterize_async(emoji: &str, side: u32, epoch: u64, tree: Arc<Tree>, cx: &mut App) {
    {
        let cdn = cx.global_mut::<Cdn>();
        let sizes = cdn.images.entry(emoji.to_owned()).or_default();
        if sizes.iter().any(|(s, _)| *s == side) {
            return;
        }
        sizes.push((side, Raster::Pending));
    }
    let task = cx
        .background_executor()
        .spawn(async move { Arc::new(RenderImage::new([image::Frame::new(render(&tree, side))])) });
    let emoji = emoji.to_owned();
    cx.spawn(async move |cx| {
        let image = task.await;
        cx.update(|cx| {
            if !cx.has_global::<Cdn>() {
                cx.drop_image(image, None);
                return;
            }
            let cdn = cx.global_mut::<Cdn>();
            if cdn.epoch != epoch || !cdn.trees.contains_key(&emoji) {
                cx.drop_image(image, None);
                return;
            }
            set_raster(cdn, &emoji, side, image);
            schedule_refresh(cx);
        });
    })
    .detach();
}

fn set_raster(cdn: &mut Cdn, emoji: &str, side: u32, image: Arc<RenderImage>) {
    let sizes = cdn.images.entry(emoji.to_owned()).or_default();
    if let Some((_, slot)) = sizes.iter_mut().find(|(s, _)| *s == side) {
        *slot = Raster::Ready(image);
    } else {
        sizes.push((side, Raster::Ready(image)));
    }
}

fn evict_excess(cdn: &mut Cdn) -> Vec<Arc<RenderImage>> {
    let mut dropped = Vec::new();
    while cdn.trees.len() > MAX_ENTRIES {
        let Some(oldest) = cdn.order.pop_front() else {
            break;
        };
        if matches!(cdn.trees.get(&oldest), Some(Fetch::Pending)) {
            cdn.order.push_back(oldest);
            break;
        }
        cdn.trees.remove(&oldest);
        if let Some(sizes) = cdn.images.remove(&oldest) {
            for (_, raster) in sizes {
                if let Raster::Ready(image) = raster {
                    dropped.push(image);
                }
            }
        }
    }
    dropped
}

async fn load(client: Arc<dyn HttpClient>, url: &str) -> Option<Tree> {
    let mut response = client.get(url, AsyncBody::empty(), true).await.ok()?;
    if !response.status().is_success() {
        return None;
    }
    let mut body = Vec::new();
    response.body_mut().read_to_end(&mut body).await.ok()?;
    Tree::from_data(&body, &Options::default()).ok()
}

fn render(tree: &Tree, side: u32) -> image::RgbaImage {
    let side = side.max(1);
    let Some(mut pixmap) = Pixmap::new(side, side) else {
        return image::RgbaImage::new(side, side);
    };
    let size = tree.size();
    let transform = Transform::from_scale(side as f32 / size.width(), side as f32 / size.height());
    resvg::render(tree, transform, &mut pixmap.as_mut());
    pixels::bgra_from_premultiplied_u8(side, side, pixmap.data())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_an_svg_to_straight_bgra() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 36 36">
            <rect x="0" y="0" width="18" height="36" fill="#ff8000"/>
            <rect x="18" y="0" width="18" height="36" fill="#0000ff" fill-opacity="0.5"/>
        </svg>"##;
        let tree = Tree::from_data(svg, &Options::default()).unwrap();
        let bgra = render(&tree, 48);
        assert_eq!(bgra.dimensions(), (48, 48));
        assert_eq!(bgra.get_pixel(4, 24).0, [0, 128, 255, 255]);
        let [b, g, r, a] = bgra.get_pixel(44, 24).0;
        assert_eq!((b, g, r), (255, 0, 0));
        assert!(a.abs_diff(128) <= 1, "{a}");
    }
}
