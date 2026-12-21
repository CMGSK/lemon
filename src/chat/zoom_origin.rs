use std::cell::Cell;
use std::sync::Arc;

use gpui_kit::*;

use lemon_theme::motion::Shape;

const MIN_VISIBLE: f32 = 0.5;

#[derive(Clone)]
pub struct ZoomOrigin {
    spot: WeakEntity<Spot>,
    radius: Pixels,
}

struct Spot(Cell<Option<Placement>>);

#[derive(Clone, Copy)]
struct Placement {
    bounds: Bounds<Pixels>,
    visible: Bounds<Pixels>,
}

impl ZoomOrigin {
    // The parent must be `relative`.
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
