//! The lit capsule behind a chosen item that glides to the next choice
//! instead of jumping: segmented selectors, the settings sidebar, the channel
//! list.
//!
//! The chosen item carries a [`Glide::mark`], which records where it landed.
//! The capsule is its container's first child, so it paints under the items,
//! but it prepaints after them, so it reads the mark of the frame it draws in.
//!
//! A virtual list with a scroll layer keeps its rows without prepainting them
//! on frames that only scroll it or leave it alone, so the mark goes stale. A
//! glide [`scrolled_by`](Glide::scrolled_by) that list notes its offset on the
//! frame each mark lands and moves a stale mark by how far the list has
//! scrolled since, which is how far the layer moved the row.

use std::cell::Cell;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;
use std::time::Instant;

use gpui_kit::*;

use crate::design::tokens::Tokens;

/// How fast the capsule settles, in radians per second: a critically damped
/// spring, so it eases in and lands without bouncing.
const STIFFNESS: f32 = 26.;
/// How close to the choice counts as there.
const SETTLED: f32 = 0.002;

#[derive(Clone, Default)]
pub struct Glide {
    spot: Rc<Cell<Option<Spot>>>,
    list: Option<ListState>,
}

/// Where the chosen item was last marked.
#[derive(Clone, Copy)]
struct Spot {
    bounds: Bounds<Pixels>,
    /// The list's offset when it was marked, which the capsule notes the
    /// frame it is marked: `None` until then.
    offset: Option<Pixels>,
}

/// Where the capsule has got to, kept across frames.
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

    /// Follows the rows of `list`, which the items are in.
    pub fn scrolled_by(mut self, list: &ListState) -> Self {
        self.list = Some(list.clone());
        self
    }

    /// Goes inside the chosen item, which must be `relative`.
    pub fn mark(&self) -> impl IntoElement + use<> {
        let spot = self.spot.clone();
        // No offset yet: a list prepaints its rows while it holds its state,
        // so the capsule notes it.
        let mark = move |bounds, _: &mut Window, _: &mut App| {
            spot.set(Some(Spot {
                bounds,
                offset: None,
            }))
        };
        canvas(mark, |_, _, _, _| {}).absolute().inset_0()
    }

    /// Lays `items` out in `container` over the capsule. `choice` names the
    /// chosen item, so the capsule knows when to set off for a new one.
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
                    // A mark left over from before this ride or this choice
                    // belongs to another item: wait for the new one's.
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
