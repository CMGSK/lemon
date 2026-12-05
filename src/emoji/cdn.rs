//! Message emoji, which Fluxer draws as SVG images from its static CDN
//! rather than with the system font.

use std::collections::HashMap;
use std::sync::Arc;

use futures::AsyncReadExt as _;
use gpui_kit::http_client::{AsyncBody, HttpClient};
use gpui_kit::{App, Global, RenderImage};
use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg::{Options, Tree};

use super::pixels;
use super::segment::codepoints;

/// `TWEMOJI_VERSION` in Fluxer's `EmojiUtils.ts`.
const VERSION: u32 = 2;

pub enum Svg {
    Loading,
    Ready(Arc<RenderImage>),
    /// No CDN, or it has no image for this emoji.
    Missing,
}

#[derive(Default)]
struct Cdn {
    base: Option<Arc<str>>,
    trees: HashMap<String, Fetch>,
    images: HashMap<(String, u32), Arc<RenderImage>>,
}

enum Fetch {
    Pending,
    Done(Option<Arc<Tree>>),
}

impl Global for Cdn {}

/// The instance's static CDN, from `.well-known/fluxer`.
pub fn set_cdn(base: Option<&str>, cx: &mut App) {
    let base = base.map(|base| Arc::from(base.trim_end_matches('/')));
    if cx.try_global::<Cdn>().is_some_and(|cdn| cdn.base == base) {
        return;
    }
    cx.set_global(Cdn {
        base,
        ..Cdn::default()
    });
    cx.refresh_windows();
}

/// The emoji drawn in a `side` by `side` device-pixel square; fetches it the
/// first time and redraws the windows once it arrives.
pub fn image(emoji: &str, side: u32, cx: &mut App) -> Svg {
    let Some(cdn) = cx.try_global::<Cdn>() else {
        return Svg::Missing;
    };
    let Some(base) = cdn.base.clone() else {
        return Svg::Missing;
    };
    let tree = match cdn.trees.get(emoji) {
        Some(Fetch::Done(Some(tree))) => tree.clone(),
        Some(Fetch::Done(None)) => return Svg::Missing,
        Some(Fetch::Pending) => return Svg::Loading,
        None => {
            fetch(&base, emoji, cx);
            return Svg::Loading;
        }
    };
    let cdn = cx.global_mut::<Cdn>();
    let image = cdn
        .images
        .entry((emoji.to_owned(), side))
        .or_insert_with(|| Arc::new(RenderImage::new([image::Frame::new(render(&tree, side))])));
    Svg::Ready(image.clone())
}

fn fetch(base: &str, emoji: &str, cx: &mut App) {
    cx.global_mut::<Cdn>()
        .trees
        .insert(emoji.to_owned(), Fetch::Pending);
    let url = format!("{base}/emoji/{}.svg?v={VERSION}", codepoints(emoji));
    let client = cx.http_client();
    let tree = cx
        .background_executor()
        .spawn(async move { load(client, &url).await });
    let emoji = emoji.to_owned();
    let base: Arc<str> = base.into();
    cx.spawn(async move |cx| {
        let tree = tree.await.map(Arc::new);
        cx.update(|cx| {
            // A sign-in to another instance replaced the CDN meanwhile.
            if cx.global::<Cdn>().base.as_ref() != Some(&base) {
                return;
            }
            cx.global_mut::<Cdn>()
                .trees
                .insert(emoji, Fetch::Done(tree));
            cx.refresh_windows();
        });
    })
    .detach();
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
    let premultiplied = pixmap
        .data()
        .as_chunks::<4>()
        .0
        .iter()
        .map(|pixel| pixel.map(|v| f32::from(v) / 255.0));
    pixels::bgra(side, side, premultiplied)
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
