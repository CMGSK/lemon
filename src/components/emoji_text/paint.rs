//! Draws each emoji over its placeholder once the text is laid out.

use gpui_kit::*;

use super::layout::EmojiLayout;
use crate::emoji::{self, Svg};

#[derive(Clone)]
pub struct Placed {
    pub emoji: SharedString,
    pub draw: Draw,
    pub start: usize,
    /// The placeholder's last space, which must share a line with its first.
    pub last: usize,
}

#[derive(Clone, Copy)]
pub enum Draw {
    /// A glyph from the color emoji font, placed by its metrics.
    Glyph(emoji::Metrics),
    /// An image filling a square that sits on its bottom edge.
    Image,
    Custom {
        id: u64,
        animated: bool,
    },
}

pub fn paint(
    text: &TextLayout,
    placed: &[Placed],
    custom_images: &[(usize, std::sync::Arc<RenderImage>)],
    layout: EmojiLayout,
    window: &mut Window,
    cx: &mut App,
) {
    let line_height = text.line_height();
    for emoji in placed {
        // Skips an emoji cut by truncation or split across lines.
        let (Some(pen), Some(last)) = (
            text.position_for_index(emoji.start),
            text.position_for_index(emoji.last),
        ) else {
            continue;
        };
        if pen.y != last.y {
            continue;
        }
        let Some(line) = text.line_layout_for_index(emoji.start) else {
            continue;
        };
        let line = &line.unwrapped_layout;
        let baseline = pen.y + (line_height - line.ascent - line.descent) / 2.0 + line.ascent;
        let pen = point(pen.x, baseline);
        match emoji.draw {
            Draw::Glyph(metrics) => {
                paint_glyph(&emoji.emoji, metrics, pen, layout.size, window, cx)
            }
            Draw::Image => paint_image(&emoji.emoji, pen, layout, window, cx),
            Draw::Custom { .. } => {
                if let Ok(index) =
                    custom_images.binary_search_by_key(&emoji.start, |(start, _)| *start)
                {
                    let origin = point(
                        window.pixel_snap(pen.x),
                        window.pixel_snap(pen.y + px(layout.drop - layout.size)),
                    );
                    let side = (layout.size * window.scale_factor()).round();
                    draw(window, origin, side, side, custom_images[index].1.clone());
                }
            }
        }
    }
}

/// `pen` is on the baseline.
fn paint_glyph(
    emoji: &str,
    metrics: emoji::Metrics,
    pen: Point<Pixels>,
    em: f32,
    window: &mut Window,
    cx: &mut App,
) {
    let scale = window.scale_factor();
    let width = (metrics.width * em * scale).round();
    let height = (metrics.height * em * scale).round();
    if width < 1.0 || height < 1.0 {
        return;
    }
    let Some(image) = emoji::image(emoji, width as u32, height as u32, cx) else {
        return;
    };
    let origin = point(
        window.pixel_snap(pen.x + px(metrics.left * em)),
        window.pixel_snap(pen.y - px(metrics.top * em)),
    );
    draw(window, origin, width, height, image);
}

/// `pen` is on the text's baseline. Until the image arrives the square stays
/// empty, as a loading `img` does; without one, the font's glyph fills it.
fn paint_image(
    emoji: &str,
    pen: Point<Pixels>,
    layout: EmojiLayout,
    window: &mut Window,
    cx: &mut App,
) {
    let scale = window.scale_factor();
    let side = (layout.size * scale).round();
    if side < 1.0 {
        return;
    }
    let origin = point(
        window.pixel_snap(pen.x),
        window.pixel_snap(pen.y + px(layout.drop - layout.size)),
    );
    match emoji::svg(emoji, side as u32, cx) {
        Svg::Ready(image) => draw(window, origin, side, side, image),
        Svg::Loading => {}
        Svg::Missing => {
            let Some(metrics) = emoji::metrics(emoji, cx) else {
                return;
            };
            let height = (side * metrics.height / metrics.width).round();
            let Some(image) = emoji::image(emoji, side as u32, height as u32, cx) else {
                return;
            };
            let top = window.pixel_snap(origin.y + px((side - height) / 2.0 / scale));
            draw(window, point(origin.x, top), side, height, image);
        }
    }
}

/// `width` and `height` are in device pixels.
fn draw(
    window: &mut Window,
    origin: Point<Pixels>,
    width: f32,
    height: f32,
    image: std::sync::Arc<RenderImage>,
) {
    let scale = window.scale_factor();
    let bounds = Bounds::new(origin, size(px(width / scale), px(height / scale)));
    window
        .paint_image(bounds, bounds, Corners::default(), image, 0, false)
        .ok();
}
