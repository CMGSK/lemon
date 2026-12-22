use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::{Bounds, Pixels, Point, Size, Styled, px};

const EDGE_INSET: f32 = 16.;
const STIFFNESS: f32 = 420.;
const DAMPING: f32 = 30.;
const LONGEST_STEP: Duration = Duration::from_millis(33);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

enum Motion {
    Resting,
    Dragged { grab: Point<f32>, at: Point<f32> },
    Snapping(Snap),
}

struct Snap {
    at: Point<f32>,
    velocity: Point<f32>,
    last_frame: Instant,
}

pub(super) struct Placement {
    container: Rc<Cell<Bounds<Pixels>>>,
    corner: Corner,
    motion: Motion,
}

impl Default for Placement {
    fn default() -> Self {
        Self {
            container: Rc::default(),
            corner: Corner::BottomRight,
            motion: Motion::Resting,
        }
    }
}

impl Placement {
    pub(super) fn container(&self) -> Rc<Cell<Bounds<Pixels>>> {
        self.container.clone()
    }

    pub(super) fn rest(&mut self) {
        self.motion = Motion::Resting;
    }

    pub(super) fn is_dragged(&self) -> bool {
        matches!(self.motion, Motion::Dragged { .. })
    }

    pub(super) fn is_snapping(&self) -> bool {
        matches!(self.motion, Motion::Snapping(_))
    }

    pub(super) fn grab(&mut self, cursor: Point<Pixels>, card: Size<f32>) {
        let at = self.position(card);
        let cursor = self.inside(cursor);
        self.motion = Motion::Dragged {
            grab: Point::new(cursor.x - at.x, cursor.y - at.y),
            at,
        };
    }

    pub(super) fn drag(&mut self, cursor: Point<Pixels>, card: Size<f32>) {
        let cursor = self.inside(cursor);
        let farthest = self.corner_position(Corner::BottomRight, card);
        if let Motion::Dragged { grab, at } = &mut self.motion {
            *at = Point::new(
                (cursor.x - grab.x).clamp(EDGE_INSET, farthest.x),
                (cursor.y - grab.y).clamp(EDGE_INSET, farthest.y),
            );
        }
    }

    pub(super) fn release(&mut self, card: Size<f32>, reduce_motion: bool) {
        let Motion::Dragged { at, .. } = self.motion else {
            return;
        };
        self.corner = self.nearest_corner(at, card);
        self.motion = if reduce_motion {
            Motion::Resting
        } else {
            Motion::Snapping(Snap {
                at,
                velocity: Point::default(),
                last_frame: Instant::now(),
            })
        };
    }

    pub(super) fn advance(&mut self, card: Size<f32>, reduce_motion: bool) {
        let target = self.corner_position(self.corner, card);
        if let Motion::Snapping(snap) = &mut self.motion {
            let step = snap.last_frame.elapsed().min(LONGEST_STEP);
            snap.last_frame = Instant::now();
            if reduce_motion || snap.arrives(target, step.as_secs_f32()) {
                self.rest();
            }
        }
    }

    pub(super) fn position(&self, card: Size<f32>) -> Point<f32> {
        match &self.motion {
            Motion::Resting => self.corner_position(self.corner, card),
            Motion::Dragged { at, .. } => *at,
            Motion::Snapping(snap) => snap.at,
        }
    }

    pub(super) fn place<E: Styled>(&self, element: E, card: Size<f32>) -> E {
        let inset = px(EDGE_INSET);
        if !matches!(self.motion, Motion::Resting) {
            let at = self.position(card).map(px);
            return element.left(at.x).top(at.y);
        }
        match self.corner {
            Corner::TopLeft => element.left(inset).top(inset),
            Corner::TopRight => element.right(inset).top(inset),
            Corner::BottomLeft => element.left(inset).bottom(inset),
            Corner::BottomRight => element.right(inset).bottom(inset),
        }
    }

    fn inside(&self, cursor: Point<Pixels>) -> Point<f32> {
        (cursor - self.container.get().origin).map(f32::from)
    }

    fn corner_position(&self, corner: Corner, card: Size<f32>) -> Point<f32> {
        let container = self.container.get().size.map(f32::from);
        let right = (container.width - EDGE_INSET - card.width).max(EDGE_INSET);
        let bottom = (container.height - EDGE_INSET - card.height).max(EDGE_INSET);
        match corner {
            Corner::TopLeft => Point::new(EDGE_INSET, EDGE_INSET),
            Corner::TopRight => Point::new(right, EDGE_INSET),
            Corner::BottomLeft => Point::new(EDGE_INSET, bottom),
            Corner::BottomRight => Point::new(right, bottom),
        }
    }

    fn nearest_corner(&self, at: Point<f32>, card: Size<f32>) -> Corner {
        let distance = |corner| {
            let corner = self.corner_position(corner, card);
            (at.x - corner.x).hypot(at.y - corner.y)
        };
        [Corner::TopLeft, Corner::TopRight, Corner::BottomLeft]
            .into_iter()
            .fold(Corner::BottomRight, |nearest, corner| {
                if distance(corner) < distance(nearest) {
                    corner
                } else {
                    nearest
                }
            })
    }
}

impl Snap {
    fn arrives(&mut self, target: Point<f32>, step: f32) -> bool {
        let spring = |at: &mut f32, velocity: &mut f32, target: f32| {
            *velocity += ((target - *at) * STIFFNESS - *velocity * DAMPING) * step;
            *at += *velocity * step;
        };
        spring(&mut self.at.x, &mut self.velocity.x, target.x);
        spring(&mut self.at.y, &mut self.velocity.y, target.y);
        (target.x - self.at.x).abs() < 0.5
            && (target.y - self.at.y).abs() < 0.5
            && self.velocity.x.hypot(self.velocity.y) < 4.
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::{point, size};

    use super::*;

    const CARD: Size<f32> = Size {
        width: 320.,
        height: 210.,
    };

    fn placement() -> Placement {
        let placement = Placement::default();
        placement.container.set(Bounds {
            origin: point(px(100.), px(50.)),
            size: size(px(1000.), px(800.)),
        });
        placement
    }

    fn drop_at(x: f32, y: f32) -> Placement {
        let mut placement = placement();
        let start = placement.position(CARD).map(px) + point(px(100.), px(50.));
        placement.grab(start, CARD);
        placement.drag(point(px(100. + x), px(50. + y)), CARD);
        placement
    }

    #[test]
    fn rests_in_the_nearest_corner() {
        for (x, y, corner) in [
            (40., 70., Corner::TopLeft),
            (620., 80., Corner::TopRight),
            (50., 500., Corner::BottomLeft),
            (640., 520., Corner::BottomRight),
        ] {
            let mut placement = drop_at(x, y);
            assert_eq!(placement.position(CARD), Point::new(x, y));
            placement.release(CARD, true);
            assert_eq!(placement.corner, corner);
            assert!(!placement.is_dragged() && !placement.is_snapping());
        }
    }

    #[test]
    fn stays_inside_the_chat_while_dragged() {
        assert_eq!(drop_at(-500., 9000.).position(CARD), Point::new(16., 574.));
    }

    #[test]
    fn springs_from_where_it_was_dropped_to_the_corner() {
        let mut placement = drop_at(40., 70.);
        placement.release(CARD, false);
        assert!(placement.is_snapping());
        assert_eq!(placement.position(CARD), Point::new(40., 70.));
        let Motion::Snapping(mut snap) = placement.motion else {
            unreachable!()
        };
        let corner = Point::new(EDGE_INSET, EDGE_INSET);
        assert!((0..120).any(|_| snap.arrives(corner, 1. / 60.)));
    }
}
