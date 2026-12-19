use std::cell::Cell;
use std::sync::Arc;

use gpui_kit::*;

use crate::design::zoom::Shape;

/// A thumbnail must show at least this much of itself for the viewer to
/// close back into it.
const MIN_VISIBLE: f32 = 0.5;

/// Where a thumbnail sits on screen, kept current for as long as it is drawn,
/// so the viewer can open from it and close back into it.
#[derive(Clone)]
pub struct ZoomOrigin {
    spot: WeakEntity<Spot>,
    radius: Pixels,
}

/// Lives while the thumbnail is drawn in consecutive frames.
struct Spot(Cell<Option<Placement>>);

#[derive(Clone, Copy)]
struct Placement {
    bounds: Bounds<Pixels>,
    /// The part of `bounds` its scroll container leaves showing.
    visible: Bounds<Pixels>,
}

impl ZoomOrigin {
    /// Tracks the element that the returned mark goes in, which must be
    /// `relative`. `key` names the thumbnail among its siblings.
    pub fn track(
        key: ElementId,
        radius: Pixels,
        window: &mut Window,
        cx: &mut App,
    ) -> (Self, impl IntoElement + use<>) {
        let key = ElementId::NamedChild(Arc::new(key), "zoom-origin".into());
        let spot = window.use_keyed_state(key, cx, |_, _| Spot(Cell::new(None)));
        let spot = spot.downgrade();
        let origin = Self {
            spot: spot.clone(),
            radius,
        };
        let mark = canvas(
            move |bounds, window, cx| {
                let visible = bounds.intersect(&window.content_mask().bounds);
                if let Some(spot) = spot.upgrade() {
                    spot.read(cx).0.set(Some(Placement { bounds, visible }));
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0();
        (origin, mark)
    }

    /// The thumbnail's shape now, unless it is gone or mostly scrolled out
    /// of view.
    pub fn shape(&self, cx: &App) -> Option<Shape> {
        let placement = self.spot.upgrade()?.read(cx).0.get()?;
        let area =
            |bounds: Bounds<Pixels>| f32::from(bounds.size.width) * f32::from(bounds.size.height);
        let shown = area(placement.bounds) > 0.
            && area(placement.visible) >= area(placement.bounds) * MIN_VISIBLE;
        shown.then_some(Shape {
            bounds: placement.bounds,
            radius: self.radius,
        })
    }
}
