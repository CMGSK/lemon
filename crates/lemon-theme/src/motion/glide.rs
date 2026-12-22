use std::cell::Cell;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;
use std::time::Instant;

use gpui_kit::*;

use crate::tokens::Tokens;

const STIFFNESS: f32 = 26.;
const SETTLED: f32 = 0.002;

#[derive(Clone, Default)]
pub struct Glide {
    spot: Rc<Cell<Option<Spot>>>,
    list: Option<ListState>,
}

#[derive(Clone, Copy)]
struct Spot {
    bounds: Bounds<Pixels>,
    offset: Option<Pixels>,
}

struct Ride {
    choice: u64,
    from: Option<Bounds<Pixels>>,
    since: Instant,
    shown: Option<Bounds<Pixels>>,
}

impl Glide {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn scrolled_by(mut self, list: &ListState) -> Self {
        self.list = Some(list.clone());
        self
    }

    // The parent must be `relative`.
    pub fn mark(&self) -> impl IntoElement + use<> {
        let spot = self.spot.clone();
        let mark = move |bounds, _: &mut Window, _: &mut App| {
            spot.set(Some(Spot {
                bounds,
                offset: None,
            }));
        };
        canvas(mark, |_, _, _, _| {}).absolute().inset_0()
    }

    pub fn track(
        self,
        container: Div,
        id: impl Into<ElementId>,
        choice: impl Hash,
        radius: Pixels,
        cx: &App,
        items: impl IntoIterator<Item = AnyElement>,
    ) -> Div {
        let items: Vec<AnyElement> = items.into_iter().collect();
        let count = items.len();
        let mut hasher = DefaultHasher::new();
        choice.hash(&mut hasher);
        let capsule = self.capsule(id.into(), hasher.finish(), radius, cx);
        container
            .relative()
            .child(capsule)
            .children(items)
            .with_dynamic_prepaint_order(move |_, _| (1..=count).chain([0]).collect())
    }

    fn capsule(self, id: ElementId, choice: u64, radius: Pixels, cx: &App) -> impl IntoElement {
        let t = Tokens::get(cx);
        let (fill_color, shadows) = (t.capsule, t.capsule_shadow());
        let corners = Corners::all(radius);
        canvas(
            move |area, window, cx| {
                let spot = self.spot.get()?;
                let offset = offset_of(self.list.as_ref());
                let fresh = spot.offset.is_none();
                let marked_at = spot.offset.unwrap_or(offset);
                self.spot.set(Some(Spot {
                    offset: Some(marked_at),
                    ..spot
                }));
                let mut target = spot.bounds;
                target.origin.y += offset - marked_at;
                let reduce_motion = cx.reduce_motion();
                let ride = window.use_keyed_state(id, cx, |_, _| Ride {
                    choice,
                    from: None,
                    since: Instant::now(),
                    shown: None,
                });
                ride.update(cx, |ride, _| {
                    let now = Instant::now();
                    let moved = ride.choice != choice;
                    if !fresh && (moved || ride.shown.is_none()) {
                        return None;
                    }
                    if moved {
                        ride.choice = choice;
                        ride.from = ride.shown.filter(|_| !reduce_motion);
                        ride.since = now;
                    }
                    let rect = match ride.from {
                        Some(from) => {
                            let x = (now - ride.since).as_secs_f32() * STIFFNESS;
                            let left = (1. + x) * (-x).exp();
                            if left <= SETTLED {
                                ride.from = None;
                                target
                            } else {
                                window.request_animation_frame();
                                lerp(from, target, 1. - left)
                            }
                        }
                        None => target,
                    };
                    ride.shown = Some(rect);
                    Some((rect, area))
                })
            },
            move |_, placed, window, _| {
                let Some((rect, area)) = placed else {
                    return;
                };
                window.with_content_mask(Some(ContentMask { bounds: area }), |window| {
                    window.paint_drop_shadows(rect, corners, &shadows);
                    window.paint_quad(fill(rect, fill_color).corner_radii(corners));
                });
            },
        )
        .absolute()
        .inset_0()
    }
}

fn offset_of(list: Option<&ListState>) -> Pixels {
    list.map_or(px(0.), |list| list.scroll_px_offset_for_scrollbar().y)
}

pub(super) fn lerp(from: Bounds<Pixels>, to: Bounds<Pixels>, by: f32) -> Bounds<Pixels> {
    let mix = |a: Pixels, b: Pixels| a + (b - a) * by;
    Bounds {
        origin: point(
            mix(from.origin.x, to.origin.x),
            mix(from.origin.y, to.origin.y),
        ),
        size: size(
            mix(from.size.width, to.size.width),
            mix(from.size.height, to.size.height),
        ),
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::{Bounds, point, px, size};

    use super::lerp;

    #[test]
    fn lerp_moves_every_edge_part_way() {
        let from = Bounds::new(point(px(0.), px(0.)), size(px(10.), px(20.)));
        let to = Bounds::new(point(px(100.), px(40.)), size(px(30.), px(20.)));
        let mid = lerp(from, to, 0.5);
        assert_eq!(mid.origin, point(px(50.), px(20.)));
        assert_eq!(mid.size, size(px(20.), px(20.)));
        assert_eq!(lerp(from, to, 1.), to);
    }
}
