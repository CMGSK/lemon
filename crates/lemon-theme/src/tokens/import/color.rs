use crate::tokens::blend_rgb;

pub(super) fn parse_color(raw: &str, backdrop: u32) -> Option<u32> {
    let raw = raw.trim().to_ascii_lowercase();
    let (rgb, alpha) = match raw.strip_prefix('#') {
        Some(hex) => parse_hex(hex)?,
        None => parse_rgb_function(&raw)?,
    };
    match alpha {
        ..=0.001 => None,
        0.999.. => Some(rgb),
        _ => Some(blend_rgb(backdrop, rgb, alpha)),
    }
}

fn parse_hex(hex: &str) -> Option<(u32, f32)> {
    let digits: Vec<u32> = hex.chars().map(|c| c.to_digit(16)).collect::<Option<_>>()?;
    let channels: Vec<u32> = match digits.len() {
        3 | 4 => digits.iter().map(|digit| digit * 17).collect(),
        6 | 8 => digits
            .chunks(2)
            .map(|pair| pair[0] * 16 + pair[1])
            .collect(),
        _ => return None,
    };
    let alpha = channels.get(3).map_or(1., |&alpha| alpha as f32 / 255.);
    Some((pack(channels[0], channels[1], channels[2]), alpha))
}

fn parse_rgb_function(raw: &str) -> Option<(u32, f32)> {
    let inner = raw
        .strip_prefix("rgba(")
        .or_else(|| raw.strip_prefix("rgb("))?
        .strip_suffix(')')?;
    let mut parts = inner
        .split([',', '/', ' '])
        .map(str::trim)
        .filter(|part| !part.is_empty());
    let mut channel = || {
        let value = parts.next()?.parse::<f32>().ok()?;
        Some(value.round().clamp(0., 255.) as u32)
    };
    let rgb = pack(channel()?, channel()?, channel()?);
    let alpha = parts.next().and_then(parse_alpha).unwrap_or(1.);
    Some((rgb, alpha))
}

fn parse_alpha(raw: &str) -> Option<f32> {
    let alpha = match raw.strip_suffix('%') {
        Some(percent) => percent.parse::<f32>().ok()? / 100.,
        None => raw.parse().ok()?,
    };
    Some(alpha.clamp(0., 1.))
}

fn pack(red: u32, green: u32, blue: u32) -> u32 {
    (red << 16) | (green << 8) | blue
}

fn channels(rgb: u32) -> [u32; 3] {
    [(rgb >> 16) & 0xff, (rgb >> 8) & 0xff, rgb & 0xff]
}

pub(super) fn is_chromatic(rgb: u32) -> bool {
    let [red, green, blue] = channels(rgb);
    red.max(green).max(blue) - red.min(green).min(blue) >= 36
}

pub(super) fn distance(a: u32, b: u32) -> u32 {
    let ([r1, g1, b1], [r2, g2, b2]) = (channels(a), channels(b));
    r1.abs_diff(r2).max(g1.abs_diff(g2)).max(b1.abs_diff(b2))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_every_notation() {
        assert_eq!(parse_color("#f08", 0), Some(0xff0088));
        assert_eq!(parse_color("#FF0088", 0), Some(0xff0088));
        assert_eq!(parse_color("rgb(255, 0, 128)", 0), Some(0xff0080));
        assert_eq!(parse_color("rgb(255 0 128 / 100%)", 0), Some(0xff0080));
    }

    #[test]
    fn blends_transparent_colors_over_the_backdrop() {
        assert_eq!(parse_color("#ffffff80", 0x000000), Some(0x808080));
        assert_eq!(parse_color("#00000000", 0xffffff), None);
        assert_eq!(
            parse_color("rgba(255, 255, 255, 50%)", 0),
            parse_color("rgba(255, 255, 255, 0.5)", 0)
        );
    }

    #[test]
    fn refuses_what_is_not_a_color() {
        for raw in [
            "",
            "#",
            "#12345",
            "#ggg",
            "#é1",
            "red",
            "rgb(1, 2)",
            "rgb(1, 2, 3",
        ] {
            assert_eq!(parse_color(raw, 0), None, "{raw}");
        }
    }
}
