use gpui_kit::{Pixels, SharedString, Size, px, size};

const FALLBACK: (u32, u32) = (300, 200);

/// An image an attachment or embed shows, sized before it loads so the row's
/// measured height never changes.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub name: SharedString,
    pub still: SharedString,
    pub animated: Option<SharedString>,
    pub size: Size<Pixels>,
    pub full: Option<SharedString>,
    /// The full image's size, when the source gives it.
    pub natural: Option<Size<Pixels>>,
}

/// How a picture takes its box.
#[derive(Clone, Copy, Debug)]
pub enum Frame {
    /// The whole image, scaled down to fit within the box.
    Fit(u32, u32),
    /// Exactly the box, with the image cropped to fill it.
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
    /// A video's still. Only the media proxy can draw one from the video;
    /// without it there is none, rather than the whole video fetched as one.
    pub fn of_video(source: Source<'_>, frame: Frame) -> Option<Self> {
        let proxied = source.proxy_url.is_some();
        Self::new(source, frame).map(|picture| match proxied {
            true => picture,
            false => Self {
                still: SharedString::default(),
                ..picture
            },
        })
    }

    pub fn has_still(&self) -> bool {
        !self.still.is_empty()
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
        let scaled = format!("width={}&height={}", requested.0 * 2, requested.1 * 2);
        let (still, animated) = match source.proxy_url {
            Some(proxy) => (
                with_query(proxy, &format!("format=webp&{scaled}&animated=false")),
                source
                    .animated
                    .then(|| with_query(proxy, &format!("{scaled}&animated=true")).into()),
            ),
            // The resize params only mean something to the media proxy.
            None => (original.to_owned(), None),
        };
        Some(Self {
            name: source.name.to_owned().into(),
            still: still.into(),
            animated,
            size: size(px(shown.0 as f32), px(shown.1 as f32)),
            full: full.map(|url| url.to_owned().into()),
            natural: natural_size,
        })
    }
}

/// Fits the image in `max` without upscaling.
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

/// The smallest scaled-down image that still covers `frame`.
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

/// Proxy URLs can be signed, so they may already carry a query.
fn with_query(url: &str, params: &str) -> String {
    let separator = if url.contains('?') { '&' } else { '?' };
    format!("{url}{separator}{params}")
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
            picture.still,
            "https://media.test/wide.png?format=webp&width=600&height=300&animated=false"
        );
    }
}
