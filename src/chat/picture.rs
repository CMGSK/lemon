use gpui_kit::{Pixels, SharedString, Size, px, size};
use reqwest::Url;

const FALLBACK: (u32, u32) = (300, 200);

#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub name: SharedString,
    pub source: SharedString,
    pub request: Option<(u32, u32)>,
    pub animated: bool,
    pub size: Size<Pixels>,
    pub full: Option<SharedString>,
    pub natural: Option<Size<Pixels>>,
}

#[derive(Clone, Copy, Debug)]
pub enum Frame {
    Fit(u32, u32),
    Fill(u32, u32),
}

pub struct Source<'a> {
    pub name: &'a str,
    pub proxy_url: Option<&'a str>,
    pub url: Option<&'a str>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub animated: bool,
}

impl Picture {
    pub fn of_video(source: Source<'_>, frame: Frame) -> Option<Self> {
        let proxied = source.proxy_url.is_some();
        Self::new(source, frame).map(|picture| match proxied {
            true => picture,
            false => Self {
                source: SharedString::default(),
                ..picture
            },
        })
    }

    pub fn has_still(&self) -> bool {
        !self.source.is_empty()
    }

    pub fn thumbnail(&self, scale: f32, animated: bool) -> SharedString {
        let Some((width, height)) = self.request else {
            return self.source.clone();
        };
        let scale = if animated { 1. } else { scale.clamp(1., 2.) };
        let pixels = |side: u32| (side as f32 * scale).ceil() as u32;
        let Ok(mut url) = Url::parse(&self.source) else {
            return self.source.clone();
        };
        {
            let mut query = url.query_pairs_mut();
            if !animated {
                query.append_pair("format", "webp");
            }
            query
                .append_pair("width", &pixels(width).to_string())
                .append_pair("height", &pixels(height).to_string())
                .append_pair("animated", &animated.to_string());
        }
        String::from(url).into()
    }

    pub fn new(source: Source<'_>, frame: Frame) -> Option<Self> {
        let full = source.url.or(source.proxy_url);
        let original = source.proxy_url.or(full)?;
        let natural = source.width.zip(source.height);
        let natural_size = natural
            .filter(|&(width, height)| width > 0 && height > 0)
            .map(|(width, height)| size(px(width as f32), px(height as f32)));
        let (shown, requested) = match frame {
            Frame::Fit(max_width, max_height) => {
                let shown = display_size(natural, (max_width, max_height));
                (shown, shown)
            }
            Frame::Fill(width, height) => ((width, height), cover_size(natural, (width, height))),
        };
        let thumbnail: SharedString = original.to_owned().into();
        Some(Self {
            name: source.name.to_owned().into(),
            request: source.proxy_url.map(|_| requested),
            animated: source.animated,
            source: thumbnail.clone(),
            size: size(px(shown.0 as f32), px(shown.1 as f32)),
            full: full.map(|url| {
                if url == original {
                    thumbnail
                } else {
                    url.to_owned().into()
                }
            }),
            natural: natural_size,
        })
    }
}

fn display_size(natural: Option<(u32, u32)>, max: (u32, u32)) -> (u32, u32) {
    let Some((width, height)) = natural.filter(|&(width, height)| width > 0 && height > 0) else {
        return (FALLBACK.0.min(max.0), FALLBACK.1.min(max.1));
    };
    let scale = (f64::from(max.0) / f64::from(width))
        .min(f64::from(max.1) / f64::from(height))
        .min(1.0);
    let fit = |side: u32| ((f64::from(side) * scale).round() as u32).max(1);
    (fit(width), fit(height))
}

fn cover_size(natural: Option<(u32, u32)>, frame: (u32, u32)) -> (u32, u32) {
    let Some((width, height)) = natural.filter(|&(width, height)| width > 0 && height > 0) else {
        return frame;
    };
    let scale = (f64::from(frame.0) / f64::from(width))
        .max(f64::from(frame.1) / f64::from(height))
        .min(1.0);
    let cover = |side: u32| ((f64::from(side) * scale).round() as u32).max(1);
    (cover(width), cover(height))
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOX: (u32, u32) = (400, 300);

    #[test]
    fn fits_pictures_in_the_box_without_upscaling() {
        assert_eq!(display_size(Some((1600, 900)), BOX), (400, 225));
        assert_eq!(display_size(Some((900, 1600)), BOX), (169, 300));
        assert_eq!(display_size(Some((120, 80)), BOX), (120, 80));
        assert_eq!(display_size(None, BOX), FALLBACK);
        assert_eq!(display_size(Some((0, 0)), BOX), FALLBACK);
        assert_eq!(display_size(None, (80, 80)), (80, 80));
    }

    #[test]
    fn a_video_without_the_proxy_has_no_still() {
        let source = |proxy_url| Source {
            name: "clip.mp4",
            proxy_url,
            url: Some("https://cdn.test/clip.mp4"),
            width: Some(1280),
            height: Some(720),
            animated: false,
        };

        let bare = Picture::of_video(source(None), Frame::Fit(400, 300)).expect("picture");
        assert!(!bare.has_still());
        assert_eq!(bare.size, size(px(400.), px(225.)));
        let proxied = Picture::of_video(
            source(Some("https://media.test/clip.mp4")),
            Frame::Fit(400, 300),
        )
        .expect("picture");
        assert!(proxied.has_still());
    }

    #[test]
    fn a_filled_frame_asks_the_proxy_for_enough_pixels_to_crop() {
        let picture = Picture::new(
            Source {
                name: "wide.png",
                proxy_url: Some("https://media.test/wide.png"),
                url: None,
                width: Some(1000),
                height: Some(500),
                animated: false,
            },
            Frame::Fill(200, 150),
        )
        .expect("picture");

        assert_eq!(picture.size, size(px(200.), px(150.)));
        assert_eq!(
            picture.thumbnail(1., false),
            "https://media.test/wide.png?format=webp&width=300&height=150&animated=false"
        );
        assert_eq!(
            picture.thumbnail(1.5, false),
            "https://media.test/wide.png?format=webp&width=450&height=225&animated=false"
        );
        assert_eq!(
            picture.thumbnail(2., false),
            "https://media.test/wide.png?format=webp&width=600&height=300&animated=false"
        );
    }
}
