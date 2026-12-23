use gpui_kit::*;

use crate::emoji::{self, Svg};
use crate::picture::sized;

#[derive(IntoElement)]
pub struct EmojiGlyph {
    emoji: SharedString,
    picture: Option<SharedString>,
    size: Pixels,
    scale: f32,
    headroom: f32,
}

impl EmojiGlyph {
    pub fn new(emoji: impl Into<SharedString>, size: Pixels) -> Self {
        Self {
            emoji: emoji.into(),
            picture: None,
            size,
            scale: 1.,
            headroom: 1.,
        }
    }

    pub fn picture(mut self, url: Option<impl Into<SharedString>>) -> Self {
        self.picture = url.map(Into::into);
        self
    }

    pub fn scale(mut self, scale: f32) -> Self {
        self.scale = scale;
        self
    }

    pub fn headroom(mut self, headroom: f32) -> Self {
        self.headroom = headroom;
        self
    }
}

impl RenderOnce for EmojiGlyph {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        let Self {
            emoji,
            picture,
            size,
            scale,
            headroom,
        } = self;
        let shown = size * scale;
        let frame = div()
            .size(size)
            .flex_none()
            .flex()
            .items_center()
            .justify_center();
        match picture {
            Some(url) => frame
                .child(
                    img(sized(&url, size * headroom, window))
                        .id(url)
                        .size(shown)
                        .flex_none()
                        .object_fit(ObjectFit::Contain),
                )
                .into_any_element(),
            None => frame
                .child(
                    canvas(
                        |_, _, _| {},
                        move |bounds, _, window, cx| {
                            paint(&emoji, bounds, scale, headroom, window, cx);
                        },
                    )
                    .size(size),
                )
                .into_any_element(),
        }
    }
}

fn paint(
    emoji: &str,
    bounds: Bounds<Pixels>,
    scale: f32,
    headroom: f32,
    window: &mut Window,
    cx: &mut App,
) {
    let factor = window.scale_factor();
    let side = f32::from(bounds.size.width);
    let raster = (side * headroom.max(scale) * factor).round();
    if raster < 1. {
        return;
    }
    let shown = side * scale;
    let square = Bounds::centered_at(bounds.center(), size(px(shown), px(shown)));
    match emoji::svg(emoji, raster as u32, cx) {
        Svg::Ready(image) => draw(window, square, image),
        Svg::Loading => {}
        Svg::Missing => {
            let Some(metrics) = emoji::metrics(emoji, cx) else {
                return;
            };
            let ratio = metrics.height / metrics.width;
            let height = (raster * ratio).round();
            let Some(image) = emoji::image(emoji, raster as u32, height as u32, cx) else {
                return;
            };
            let glyph = Bounds::centered_at(bounds.center(), size(px(shown), px(shown * ratio)));
            draw(window, glyph, image);
        }
    }
}

fn draw(window: &mut Window, bounds: Bounds<Pixels>, image: std::sync::Arc<RenderImage>) {
    window
        .paint_image(bounds, bounds, Corners::default(), image, 0, false)
        .ok();
}
