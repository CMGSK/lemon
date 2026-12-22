use gpui_kit::{Hsla, Rgba};

// `Hsla::blend` keeps the alpha of the bottom color, so a tint on glass never shows.
pub fn over(bottom: Hsla, top: Hsla) -> Hsla {
    let (below, above) = (Rgba::from(bottom), Rgba::from(top));
    let alpha = above.a + below.a * (1. - above.a);
    if alpha <= 0. {
        return bottom;
    }
    let mix = |below_channel: f32, above_channel: f32| {
        (above_channel * above.a + below_channel * below.a * (1. - above.a)) / alpha
    };
    Rgba {
        r: mix(below.r, above.r),
        g: mix(below.g, above.g),
        b: mix(below.b, above.b),
        a: alpha,
    }
    .into()
}
