use std::ops::Range;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::*;

const HEIGHT: f32 = 0.9 * 1.375;
const RADIUS: Rems = Rems(0.25);

#[derive(Clone, Copy)]
pub struct PillColors {
    pub text: Hsla,
    fill: Hsla,
    border: Hsla,
}

impl PillColors {
    pub fn is_dark(cx: &App) -> bool {
        cx.theme().is_dark()
    }

    pub fn new(cx: &App) -> Self {
        let (lightness, border_alpha) = match Self::is_dark(cx) {
            true => (0.70, 0.3),
            false => (0.45, 0.4),
        };
        let text = hsla(198. / 360., 0.92, lightness, 1.);
        Self {
            text,
            fill: text.opacity(0.2),
            border: text.opacity(border_alpha * 0.75),
        }
    }

    pub fn for_role(color: u32, is_dark: bool) -> Self {
        let border_alpha = if is_dark { 0.3 } else { 0.4 };
        let text: Hsla = rgb(color).into();

        Self {
            text,
            fill: text.opacity(0.2),
            border: text.opacity(border_alpha * 0.75),
        }
    }
}

pub struct Pill {
    pub range: Range<usize>,
    pub colors: PillColors,
}

pub fn paint(
    text: &TextLayout,
    content: &str,
    pills: &[Pill],
    font_size: Pixels,
    window: &mut Window,
) {
    let line_height = text.line_height();
    let height = font_size * HEIGHT;
    let radius = RADIUS.to_pixels(window.rem_size());
    for pill in pills {
        let (Some(mut start), Some(end)) = (
            text.position_for_index(pill.range.start),
            text.position_for_index(pill.range.end),
        ) else {
            continue;
        };
        if start.y != end.y {
            // gpui places the index a line wraps at on the end of the line
            // above, so a pill right after a wrap starts the next line.
            let first = content[pill.range.start..]
                .chars()
                .next()
                .map_or(0, char::len_utf8);
            match text.position_for_index(pill.range.start + first) {
                Some(after) if after.y == end.y => start = point(text.bounds().left(), end.y),
                _ => continue,
            }
        }
        // gpui centers the glyphs in the line.
        let top = start.y + (line_height - height) / 2.;
        let bounds = Bounds::from_corners(point(start.x, top), point(end.x, top + height));
        window.paint_quad(quad(
            bounds,
            radius,
            pill.colors.fill,
            px(1.),
            pill.colors.border,
            BorderStyle::Solid,
        ));
    }
}
