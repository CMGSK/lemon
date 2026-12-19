//! Where the viewer puts a picture: fitted to the window without upscaling,
//! magnified on request, and panned no further than it overhangs.

use gpui_kit::{Bounds, Pixels, Point, Size, point, px, size};

/// The share of the window a fitted picture may fill.
const FIT: f32 = 0.7;
/// How much bigger a magnified picture is than a fitted one.
const MAGNIFIED: f32 = 2.5;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Placement {
    /// Where the picture sits, in window coordinates.
    pub bounds: Bounds<Pixels>,
    /// `pan`, held within reach.
    pub pan: Point<Pixels>,
    /// How far it can pan each way: half of what overhangs the window.
    pub pan_limit: Point<Pixels>,
}

/// Places a picture of `natural` size in a window of `viewport` size,
/// centered and then moved by `pan`.
pub(super) fn place(
    natural: Size<Pixels>,
    viewport: Size<Pixels>,
    magnified: bool,
    pan: Point<Pixels>,
) -> Placement {
    let natural = natural.map(|side| side.max(px(1.)));
    let fit = (viewport.width * FIT / natural.width)
        .min(viewport.height * FIT / natural.height)
        .min(1.);
    let scale = if magnified { fit * MAGNIFIED } else { fit };
    let shown = size(natural.width * scale, natural.height * scale);
    let pan_limit = point(
        (shown.width - viewport.width).max(px(0.)) * 0.5,
        (shown.height - viewport.height).max(px(0.)) * 0.5,
    );
    let pan = pan.clamp(&pan_limit.map(|axis| -axis), &pan_limit);
    let origin = point(
        (viewport.width - shown.width) * 0.5 + pan.x,
        (viewport.height - shown.height) * 0.5 + pan.y,
    );
    Placement {
        bounds: Bounds::new(origin, shown),
        pan,
        pan_limit,
    }
}

/// The pan that magnifies a fitted picture about `pointer`, so the spot under
/// it stays put; `place` holds it within reach.
pub(super) fn magnify_at(
    natural: Size<Pixels>,
    viewport: Size<Pixels>,
    pointer: Point<Pixels>,
) -> Point<Pixels> {
    let fitted = place(natural, viewport, false, Point::default()).bounds;
    let magnified = place(natural, viewport, true, Point::default()).bounds;
    let spot = |start: Pixels, length: Pixels, at: Pixels| ((at - start) / length).clamp(0., 1.);
    point(
        pointer.x
            - magnified.size.width * spot(fitted.origin.x, fitted.size.width, pointer.x)
            - magnified.origin.x,
        pointer.y
            - magnified.size.height * spot(fitted.origin.y, fitted.size.height, pointer.y)
            - magnified.origin.y,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOW: Size<Pixels> = size(px(1000.), px(800.));

    #[test]
    fn a_big_picture_fits_in_the_middle_of_the_window() {
        let placed = place(size(px(2000.), px(1000.)), WINDOW, false, Point::default());
        assert_eq!(placed.bounds.size, size(px(700.), px(350.)));
        assert_eq!(placed.bounds.origin, point(px(150.), px(225.)));
        assert_eq!(placed.pan_limit, Point::default());
    }

    #[test]
    fn a_small_picture_keeps_its_size() {
        let placed = place(size(px(120.), px(80.)), WINDOW, false, Point::default());
        assert_eq!(placed.bounds.size, size(px(120.), px(80.)));
    }

    #[test]
    fn a_magnified_picture_pans_only_as_far_as_it_overhangs() {
        let pan = point(px(-5000.), px(10.));
        let placed = place(size(px(2000.), px(1000.)), WINDOW, true, pan);
        assert_eq!(placed.bounds.size, size(px(1750.), px(875.)));
        assert_eq!(placed.pan_limit, point(px(375.), px(37.5)));
        assert_eq!(placed.pan, point(px(-375.), px(10.)));
        assert_eq!(placed.bounds.origin, point(px(-750.), px(-27.5)));
    }

    #[test]
    fn magnifying_keeps_the_clicked_spot_under_the_pointer() {
        let natural = size(px(2000.), px(1000.));
        // A quarter of the way across the fitted picture, halfway down.
        let pointer = point(px(325.), px(400.));
        let pan = magnify_at(natural, WINDOW, pointer);
        let placed = place(natural, WINDOW, true, pan).bounds;
        let spot = placed.origin + point(placed.size.width * 0.25, placed.size.height * 0.5);
        assert_eq!(spot, pointer);
    }

    #[test]
    fn magnifying_near_an_edge_stops_at_the_edge() {
        let natural = size(px(2000.), px(1000.));
        let pan = magnify_at(natural, WINDOW, point(px(150.), px(225.)));
        let placed = place(natural, WINDOW, true, pan);
        assert_eq!(placed.pan, point(px(375.), px(37.5)));
    }
}
