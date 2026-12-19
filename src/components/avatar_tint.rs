use std::future::Future;

use gpui_kit::{App, Asset, Hsla, ImageAssetLoader, Resource, Rgba, SharedString, Window};

use crate::components::user_avatar::AvatarSource;
use crate::design::{hue, tokens::Tokens};

/// Pixels looked at per picture, spread evenly across it.
const SAMPLES: usize = 4096;

/// A picture's average colour, as a call tile's fill. Averaging blends the
/// picture into one soft colour, as Discord's tiles do, where its most common
/// colour is often just a plain background.
///
/// Remembers one colour per picture, so the decoded picture is dropped as
/// soon as it is sampled.
enum AvatarTint {}

impl Asset for AvatarTint {
    type Source = SharedString;
    type Output = Option<Hsla>;

    fn load(
        url: Self::Source,
        cx: &mut App,
    ) -> impl Future<Output = Self::Output> + Send + 'static {
        let image = ImageAssetLoader::load(Resource::Uri(url.into()), cx);
        async move { average(image.await.ok()?.as_bytes(0)?) }
    }
}

/// The fill behind someone's avatar: their picture's average colour once it has
/// loaded, or the colour of their initials when they have no picture. `None`
/// while the picture loads.
pub fn avatar_tint(
    name: &SharedString,
    source: Option<&AvatarSource>,
    window: &mut Window,
    cx: &mut App,
) -> Option<Hsla> {
    match source {
        Some(source) => window.use_asset::<AvatarTint>(&source.still, cx).flatten(),
        None => Some(Tokens::get(cx).tint(hue::of(name)).0),
    }
}

/// The average of the opaque pixels in `bgra`.
fn average(bgra: &[u8]) -> Option<Hsla> {
    let (mut count, mut sum) = (0u32, [0u32; 3]);
    let pixels = bgra.len() / 4;
    let step = pixels.div_ceil(SAMPLES).max(1);
    for &[b, g, r, a] in bgra.as_chunks::<4>().0.iter().step_by(step) {
        if a < 128 {
            continue;
        }
        count += 1;
        for (total, c) in sum.iter_mut().zip([r, g, b]) {
            *total += c as u32;
        }
    }
    let [r, g, b] = sum;
    if count == 0 {
        return None;
    }
    let channel = |sum: u32| sum as f32 / count as f32 / 255.;
    Some(
        Rgba {
            r: channel(r),
            g: channel(g),
            b: channel(b),
            a: 1.,
        }
        .into(),
    )
}

#[cfg(test)]
mod tests {
    use gpui_kit::Rgba;

    use super::average;

    fn image(pixels: &[([u8; 3], u8, usize)]) -> Vec<u8> {
        pixels
            .iter()
            .flat_map(|&([r, g, b], a, count)| std::iter::repeat_n([b, g, r, a], count))
            .flatten()
            .collect()
    }

    fn rgb(bgra: &[u8]) -> Option<[u8; 3]> {
        let color = Rgba::from(average(bgra)?);
        Some([color.r, color.g, color.b].map(|c| (c * 255.).round() as u8))
    }

    #[test]
    fn a_plain_picture_is_its_own_colour() {
        assert_eq!(
            rgb(&image(&[([200, 40, 90], 255, 100)])),
            Some([200, 40, 90])
        );
    }

    #[test]
    fn colours_blend_by_how_much_of_the_picture_they_cover() {
        let picture = image(&[([0, 100, 200], 255, 25), ([200, 100, 0], 255, 75)]);
        assert_eq!(rgb(&picture), Some([150, 100, 50]));
    }

    #[test]
    fn see_through_pixels_are_ignored() {
        let picture = image(&[([0, 0, 0], 0, 90), ([30, 200, 60], 255, 10)]);
        assert_eq!(rgb(&picture), Some([30, 200, 60]));
        assert_eq!(rgb(&image(&[([0, 0, 0], 0, 10)])), None);
    }
}
