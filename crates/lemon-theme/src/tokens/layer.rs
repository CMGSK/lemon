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

#[cfg(test)]
mod tests {
    use gpui_kit::{hsla, transparent_black};

    use super::over;

    #[test]
    fn a_tint_on_glass_makes_it_more_opaque() {
        let glass = hsla(0.6, 0.4, 0.92, 0.10);
        let tint = hsla(0.6, 0.3, 0.96, 0.06);
        let layered = over(glass, tint);
        assert!((layered.a - 0.154).abs() < 1e-3);
    }

    #[test]
    fn a_tint_on_nothing_is_the_tint() {
        let tint = hsla(0.5, 0.5, 0.5, 0.25);
        let layered = over(transparent_black(), tint);
        assert!((layered.a - tint.a).abs() < 1e-3 && (layered.l - tint.l).abs() < 1e-3);
    }

    #[test]
    fn an_opaque_color_stays_opaque() {
        let solid = hsla(0.1, 0.9, 0.5, 1.);
        assert_eq!(over(solid, hsla(0., 0., 0., 0.08)).a, 1.);
    }
}
