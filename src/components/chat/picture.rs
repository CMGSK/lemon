use gpui_kit::{Pixels, SharedString, Size, px, size};

const FALLBACK: (u32, u32) = (300, 200);

/// The widths the media proxy is asked for, as Fluxer's own client asks:
/// requests from every client land on the same few cached variants.
const LADDER: [u32; 33] = [
    16, 20, 22, 24, 28, 32, 40, 44, 48, 56, 60, 64, 80, 96, 100, 128, 160, 240, 256, 300, 320, 480,
    512, 600, 640, 1024, 1280, 1536, 2048, 3072, 4096, 8192, 16384,
];

/// An image an attachment or embed shows, sized before it loads so the row's
/// measured height never changes. Its URLs depend on the window's scale
/// factor, so they are built when it is drawn.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub name: SharedString,
    pub size: Size<Pixels>,
    pub full: Option<SharedString>,
    url: SharedString,
    /// What to ask the media proxy for, when `url` is the proxy's.
    request: Option<Request>,
    animated: bool,
    has_still: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Request {
    /// The box the image covers, in logical pixels.
    covers: (u32, u32),
    natural: Option<(u32, u32)>,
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
        Self::new(source, frame).map(|picture| Self {
            has_still: picture.request.is_some(),
            ..picture
        })
    }

    pub fn new(source: Source<'_>, frame: Frame) -> Option<Self> {
        let full = source.url.or(source.proxy_url);
        let url = source.proxy_url.or(full)?;
        let natural = source
            .width
            .zip(source.height)
            .filter(|&(width, height)| width > 0 && height > 0);
        let (shown, covers) = match frame {
            Frame::Fit(max_width, max_height) => {
                let shown = display_size(natural, (max_width, max_height));
                (shown, shown)
            }
            Frame::Fill(width, height) => ((width, height), cover_size(natural, (width, height))),
        };
        Some(Self {
            name: source.name.to_owned().into(),
            size: size(px(shown.0 as f32), px(shown.1 as f32)),
            full: full.map(|url| url.to_owned().into()),
            url: url.to_owned().into(),
            // The resize params only mean something to the media proxy.
            request: source.proxy_url.map(|_| Request { covers, natural }),
            animated: source.animated,
            has_still: true,
        })
    }

    pub fn is_animated(&self) -> bool {
        self.animated
    }

    /// The first frame, sized for a window at `scale`.
    pub fn still(&self, scale: f32) -> Option<SharedString> {
        self.has_still
            .then(|| self.variant(scale, "format=webp&", "animated=false"))
    }

    /// Every frame, sized for a window at `scale`.
    pub fn animated(&self, scale: f32) -> Option<SharedString> {
        self.animated
            .then(|| self.variant(scale, "", "animated=true"))
    }

    fn variant(&self, scale: f32, format: &str, animated: &str) -> SharedString {
        let Some(request) = self.request else {
            return self.url.clone();
        };
        let width = request
            .width(scale)
            .map(|width| format!("width={width}&"))
            .unwrap_or_default();
        with_query(&self.url, &format!("{format}{width}{animated}")).into()
    }
}

impl Request {
    /// The width to ask for so the image covers its box at `scale`, on the
    /// ladder; `None` when the original is no bigger than that. Only the
    /// width, which keeps the original's shape.
    fn width(self, scale: f32) -> Option<u32> {
        let (width, height) = self.covers;
        let longest = width.max(height).max(1);
        let snapped = snap(longest as f32 * scale, scale >= 2.0);
        let wanted =
            ((f64::from(width) * f64::from(snapped) / f64::from(longest)).round() as u32).max(1);
        match self.natural {
            Some((natural_width, natural_height))
                if snapped >= natural_width.max(natural_height) || wanted >= natural_width =>
            {
                None
            }
            _ => Some(wanted),
        }
    }
}

/// The ladder width at or above `target`; on dense screens, the one just
/// below when it is within a tenth, where the loss cannot be seen.
fn snap(target: f32, allow_downscale: bool) -> u32 {
    let below = LADDER.iter().rev().find(|&&rung| rung as f32 <= target);
    match below {
        Some(&below) if allow_downscale && target / below as f32 <= 1.1 => below,
        _ => LADDER
            .into_iter()
            .find(|&rung| target <= rung as f32)
            .unwrap_or(LADDER[LADDER.len() - 1]),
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
        assert_eq!(bare.still(1.), None);
        assert_eq!(bare.size, size(px(400.), px(225.)));
        let proxied = Picture::of_video(
            source(Some("https://media.test/clip.mp4")),
            Frame::Fit(400, 300),
        )
        .expect("picture");
        assert!(proxied.still(1.).is_some());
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
            picture.still(1.).as_deref(),
            Some("https://media.test/wide.png?format=webp&width=300&animated=false")
        );
        assert_eq!(
            picture.still(2.).as_deref(),
            Some("https://media.test/wide.png?format=webp&width=600&animated=false")
        );
    }

    #[test]
    fn asks_for_the_pixels_the_screen_has_on_the_shared_ladder() {
        let gif = |width, height| {
            Picture::new(
                Source {
                    name: "cat.gif",
                    proxy_url: Some("https://media.test/cat.gif"),
                    url: None,
                    width: Some(width),
                    height: Some(height),
                    animated: true,
                },
                Frame::Fit(400, 300),
            )
            .expect("picture")
        };

        let big = gif(1600, 1200);
        assert_eq!(
            big.animated(1.).as_deref(),
            Some("https://media.test/cat.gif?width=480&animated=true")
        );
        assert_eq!(
            big.animated(1.5).as_deref(),
            Some("https://media.test/cat.gif?width=600&animated=true")
        );
        assert_eq!(
            big.animated(2.).as_deref(),
            Some("https://media.test/cat.gif?width=1024&animated=true")
        );
        // Already no bigger than the screen needs: the original, not a
        // copy the proxy has to make.
        assert_eq!(
            gif(800, 600).animated(2.).as_deref(),
            Some("https://media.test/cat.gif?animated=true")
        );
        assert_eq!(
            gif(800, 600).still(2.).as_deref(),
            Some("https://media.test/cat.gif?format=webp&animated=false")
        );
    }
}
