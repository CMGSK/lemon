use std::future::Future;
use std::sync::Arc;

use gpui_kit::{
    App, Asset, ImageAssetLoader, ImageCacheError, Pixels, RenderImage, Resource, SharedString,
    SharedUri, Window,
};
use image::imageops::{FilterType, resize};
use image::{Frame, Rgba, Rgba32FImage, RgbaImage};

const MARK: &str = "#px=";

pub fn sized(url: &str, shown: Pixels, window: &Window) -> SharedString {
    let pixels = (f32::from(shown) * window.scale_factor()).round().max(1.);
    format!("{url}{MARK}{pixels}").into()
}

pub fn wanted_pixels(url: &str) -> Option<u32> {
    url.rsplit_once(MARK)?.1.parse().ok()
}

pub enum SizedImage {}

impl Asset for SizedImage {
    type Source = SharedUri;
    type Output = Result<Arc<RenderImage>, ImageCacheError>;

    fn load(url: SharedUri, cx: &mut App) -> impl Future<Output = Self::Output> + Send + 'static {
        let pixels = wanted_pixels(&url);
        let image = ImageAssetLoader::load(Resource::Uri(url), cx);
        async move {
            let image = image.await?;
            Ok(pixels
                .and_then(|pixels| shrink_image(&image, pixels))
                .map_or(image, Arc::new))
        }
    }
}

fn shrink_image(image: &RenderImage, pixels: u32) -> Option<RenderImage> {
    let frames: Option<Vec<Frame>> = (0..image.frame_count())
        .map(|at| {
            let size = image.size(at);
            let (width, height) = (size.width.0 as u32, size.height.0 as u32);
            let picture = RgbaImage::from_raw(width, height, image.as_bytes(at)?.to_vec())?;
            Some(Frame::from_parts(
                shrink(&picture, pixels)?,
                0,
                0,
                image.delay(at),
            ))
        })
        .collect();
    Some(RenderImage::new(frames?))
}

pub(super) fn shrink(picture: &RgbaImage, pixels: u32) -> Option<RgbaImage> {
    let (width, height) = picture.dimensions();
    let shorter = width.min(height);
    if shorter <= pixels {
        return None;
    }
    let side = |side: u32| ((side * pixels) as f32 / shorter as f32).round() as u32;
    // Blending with see-through pixels would drag their hidden colour in.
    let weighted = Rgba32FImage::from_fn(width, height, |x, y| {
        let [r, g, b, a] = picture.get_pixel(x, y).0.map(|c| f32::from(c) / 255.);
        Rgba([r * a, g * a, b * a, a])
    });
    let small = resize(&weighted, side(width), side(height), FilterType::CatmullRom);
    Some(RgbaImage::from_fn(small.width(), small.height(), |x, y| {
        let [r, g, b, a] = small.get_pixel(x, y).0;
        let alpha = a.clamp(0., 1.);
        let colour = |c: f32| if alpha > 0. { c / alpha } else { 0. };
        Rgba(
            [colour(r), colour(g), colour(b), alpha]
                .map(|c| (c.clamp(0., 1.) * 255.).round() as u8),
        )
    }))
}

#[cfg(test)]
mod tests {
    use image::{Rgba, RgbaImage};

    use super::{shrink, wanted_pixels};

    #[test]
    fn fine_stripes_blend_instead_of_turning_into_speckles() {
        let stripes = RgbaImage::from_fn(80, 80, |x, _| {
            let ink = if x % 2 == 0 { 0 } else { 255 };
            Rgba([ink, ink, ink, 255])
        });
        let small = shrink(&stripes, 36).unwrap();
        assert_eq!(small.dimensions(), (36, 36));
        let inside = small
            .enumerate_pixels()
            .filter(|(x, ..)| (2..34).contains(x));
        for (x, _, pixel) in inside {
            assert!((90..=165).contains(&pixel[0]), "{x}: {pixel:?}");
        }
    }

    #[test]
    fn see_through_pixels_leave_no_dark_rim() {
        let half = RgbaImage::from_fn(64, 64, |x, _| match x < 32 {
            true => Rgba([250, 200, 40, 255]),
            false => Rgba([0, 0, 0, 0]),
        });
        for pixel in shrink(&half, 22).unwrap().pixels().filter(|p| p[3] > 20) {
            assert!(pixel[0] >= 245, "{pixel:?}");
        }
    }

    #[test]
    fn small_pictures_stay_as_they_are_and_wide_ones_keep_their_shape() {
        assert!(shrink(&RgbaImage::new(36, 36), 36).is_none());
        assert_eq!(
            shrink(&RgbaImage::new(128, 64), 32).unwrap().dimensions(),
            (64, 32)
        );
    }

    #[test]
    fn the_wanted_size_travels_with_the_address() {
        assert_eq!(
            wanted_pixels("https://a.test/b.webp?size=80#px=36"),
            Some(36)
        );
        assert_eq!(wanted_pixels("https://a.test/b.webp?size=80"), None);
    }
}
