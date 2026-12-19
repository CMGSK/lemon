//! A picture growing from where it sat to the viewer and shrinking back: a
//! spring carries it between the two shapes, slightly past the viewer on the
//! way in and straight into the thumbnail on the way out. Reduce motion fades
//! it in place instead, and a thumbnail that is gone when it closes makes it
//! fade and shrink where it is.
//!
//! The caller passes the time each frame took, so the motion is pure.

use std::time::Duration;

use gpui_kit::{Bounds, Pixels, point, size};

use super::glide::lerp;

/// Underdamped, so the picture runs a little past the viewer and settles.
const OPEN: Spring = Spring {
    stiffness: 230.,
    damping: 19.,
};
/// Near critical, so it lands in the thumbnail without passing it.
const CLOSE: Spring = Spring {
    stiffness: 320.,
    damping: 36.,
};
/// The integration step: small enough to stay stable at either stiffness.
const STEP: f32 = 1. / 240.;
/// A long frame moves the spring this far at most, so a stall never jumps it.
const MAX_FRAME: f32 = 0.032;
const REST_SPEED: f32 = 0.002;
const REST_DISTANCE: f32 = 0.0015;
/// Reduce motion's fade, both ways.
const FADE: f32 = 0.16;
/// How long a picture whose thumbnail is gone takes to fade out.
const SHRINK: f32 = 0.14;
/// The scale it fades out to.
const SHRUNK: f32 = 0.9;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Spring {
    stiffness: f32,
    damping: f32,
}

/// A rounded rectangle, in window coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shape {
    pub bounds: Bounds<Pixels>,
    pub radius: Pixels,
}

/// What a frame draws: the picture's shape, its opacity, and how far the
/// rest of the app has dimmed, both 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub shape: Shape,
    pub opacity: f32,
    pub dim: f32,
}

#[derive(Clone, Copy, Debug)]
enum Motion {
    /// Morphs from `origin` at 0 to the viewer at 1.
    Spring {
        origin: Shape,
        spring: Spring,
        x: f32,
        velocity: f32,
        target: f32,
    },
    /// Fades in place from `from` to `to`, scaled down as it fades when
    /// `shrinks`.
    Fade {
        from: f32,
        to: f32,
        elapsed: f32,
        duration: f32,
        shrinks: bool,
    },
}

#[derive(Clone, Copy, Debug)]
pub struct Zoom {
    motion: Motion,
    closing: bool,
}

impl Zoom {
    /// Opens from the thumbnail's shape, or fades in when there is none or
    /// motion is reduced.
    pub fn open(origin: Option<Shape>, reduce_motion: bool) -> Self {
        let motion = match origin.filter(|_| !reduce_motion) {
            Some(origin) => Motion::Spring {
                origin,
                spring: OPEN,
                x: 0.,
                velocity: 0.,
                target: 1.,
            },
            None => fade(0., 1., FADE, false),
        };
        Self {
            motion,
            closing: false,
        }
    }

    /// Heads back into the thumbnail at its shape now, or fades out when it
    /// is gone or motion is reduced.
    pub fn close(&mut self, origin: Option<Shape>, reduce_motion: bool) {
        if self.closing {
            return;
        }
        self.closing = true;
        let (shown, velocity) = match self.motion {
            Motion::Spring { x, velocity, .. } => (x, velocity),
            Motion::Fade { .. } => (self.value(), 0.),
        };
        self.motion = match (origin, reduce_motion) {
            (_, true) => fade(shown.clamp(0., 1.), 0., FADE, false),
            (None, false) => fade(shown.clamp(0., 1.), 0., SHRINK, true),
            (Some(origin), false) => Motion::Spring {
                origin,
                spring: CLOSE,
                x: shown,
                velocity,
                target: 0.,
            },
        };
    }

    pub fn is_closing(&self) -> bool {
        self.closing
    }

    /// Whether it has come to rest, open or closed.
    pub fn settled(&self) -> bool {
        match self.motion {
            Motion::Spring { x, target, .. } => x == target,
            Motion::Fade {
                elapsed, duration, ..
            } => elapsed >= duration,
        }
    }

    /// Whether it has finished closing, so the viewer can go.
    pub fn closed(&self) -> bool {
        self.closing && self.settled()
    }

    pub fn advance(&mut self, frame: Duration) {
        let frame = frame.as_secs_f32();
        match &mut self.motion {
            Motion::Spring {
                spring,
                x,
                velocity,
                target,
                ..
            } => {
                let mut left = frame.min(MAX_FRAME);
                while left > 0. && *x != *target {
                    let h = left.min(STEP);
                    left -= h;
                    let pull = -spring.stiffness * (*x - *target) - spring.damping * *velocity;
                    *velocity += pull * h;
                    *x += *velocity * h;
                    if velocity.abs() < REST_SPEED && (*x - *target).abs() < REST_DISTANCE {
                        *x = *target;
                        *velocity = 0.;
                    }
                }
            }
            Motion::Fade {
                elapsed, duration, ..
            } => *elapsed = (*elapsed + frame).min(*duration),
        }
    }

    /// The pose to draw, given the viewer's shape this frame.
    pub fn pose(&self, viewer: Shape) -> Pose {
        match self.motion {
            Motion::Spring { origin, x, .. } => {
                let shown = x.clamp(0., 1.);
                Pose {
                    shape: Shape {
                        bounds: lerp(origin.bounds, viewer.bounds, x),
                        radius: origin.radius + (viewer.radius - origin.radius) * shown,
                    },
                    opacity: 1.,
                    dim: shown,
                }
            }
            Motion::Fade { shrinks, .. } => {
                let value = self.value();
                let scale = if shrinks {
                    SHRUNK + (1. - SHRUNK) * value
                } else {
                    1.
                };
                Pose {
                    shape: Shape {
                        bounds: scaled(viewer.bounds, scale),
                        radius: viewer.radius * scale,
                    },
                    opacity: value,
                    dim: value,
                }
            }
        }
    }

    /// How far a fade has come, eased out.
    fn value(&self) -> f32 {
        match self.motion {
            Motion::Spring { x, .. } => x.clamp(0., 1.),
            Motion::Fade {
                from,
                to,
                elapsed,
                duration,
                ..
            } => {
                let left = 1. - elapsed / duration;
                from + (to - from) * (1. - left * left * left)
            }
        }
    }
}

fn fade(from: f32, to: f32, duration: f32, shrinks: bool) -> Motion {
    Motion::Fade {
        from,
        to,
        elapsed: 0.,
        duration,
        shrinks,
    }
}

/// `bounds` scaled about its center.
fn scaled(bounds: Bounds<Pixels>, scale: f32) -> Bounds<Pixels> {
    let shrunk = size(bounds.size.width * scale, bounds.size.height * scale);
    let center = bounds.center();
    Bounds {
        origin: point(
            center.x - shrunk.width * 0.5,
            center.y - shrunk.height * 0.5,
        ),
        size: shrunk,
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::{point, px};

    use super::*;

    const FRAME: Duration = Duration::from_micros(16_667);

    fn shape(x: f32, y: f32, width: f32, height: f32, radius: f32) -> Shape {
        Shape {
            bounds: Bounds::new(point(px(x), px(y)), size(px(width), px(height))),
            radius: px(radius),
        }
    }

    fn thumbnail() -> Shape {
        shape(80., 400., 200., 150., 14.)
    }

    fn viewer() -> Shape {
        shape(200., 100., 800., 600., 18.)
    }

    /// Runs frames until it settles, returning every pose on the way.
    fn run(zoom: &mut Zoom) -> Vec<Pose> {
        let mut poses = Vec::new();
        for _ in 0..600 {
            zoom.advance(FRAME);
            poses.push(zoom.pose(viewer()));
            if zoom.settled() {
                return poses;
            }
        }
        panic!("never settled");
    }

    #[test]
    fn opening_starts_at_the_thumbnail_and_settles_at_the_viewer() {
        let mut zoom = Zoom::open(Some(thumbnail()), false);
        let first = zoom.pose(viewer());
        assert_eq!(first.shape, thumbnail());
        assert_eq!(first.dim, 0.);

        let poses = run(&mut zoom);
        let last = poses.last().expect("poses");
        assert_eq!(last.shape, viewer());
        assert_eq!((last.opacity, last.dim), (1., 1.));
        assert!(poses.len() < 90, "took {} frames", poses.len());
        assert!(!zoom.closed());
    }

    #[test]
    fn opening_runs_slightly_past_the_viewer() {
        let mut zoom = Zoom::open(Some(thumbnail()), false);
        let widest = run(&mut zoom)
            .iter()
            .map(|pose| pose.shape.bounds.size.width)
            .fold(px(0.), Pixels::max);
        let growth = viewer().bounds.size.width - thumbnail().bounds.size.width;
        assert!(widest > viewer().bounds.size.width + growth * 0.02);
        assert!(widest < viewer().bounds.size.width + growth * 0.15);
    }

    #[test]
    fn closing_lands_in_the_thumbnail_where_it_is_now() {
        let mut zoom = Zoom::open(Some(thumbnail()), false);
        run(&mut zoom);
        let moved = shape(80., 360., 200., 150., 14.);
        zoom.close(Some(moved), false);

        let poses = run(&mut zoom);
        assert!(zoom.closed());
        let last = poses.last().expect("poses");
        assert_eq!(last.shape, moved);
        assert_eq!(last.dim, 0.);
        let narrowest = poses
            .iter()
            .map(|pose| pose.shape.bounds.size.width)
            .fold(px(f32::MAX), Pixels::min);
        assert!(narrowest > moved.bounds.size.width - px(0.5));
    }

    #[test]
    fn closing_mid_flight_turns_back_from_where_it_got_to() {
        let mut zoom = Zoom::open(Some(thumbnail()), false);
        for _ in 0..5 {
            zoom.advance(FRAME);
        }
        let reached = zoom.pose(viewer()).shape;
        zoom.close(Some(thumbnail()), false);
        assert_eq!(zoom.pose(viewer()).shape, reached);
        run(&mut zoom);
        assert_eq!(zoom.pose(viewer()).shape, thumbnail());
    }

    #[test]
    fn a_gone_thumbnail_fades_and_shrinks_in_place() {
        let mut zoom = Zoom::open(Some(thumbnail()), false);
        run(&mut zoom);
        zoom.close(None, false);

        let poses = run(&mut zoom);
        assert!(zoom.closed());
        assert!(poses.len() < 15, "took {} frames", poses.len());
        let last = poses.last().expect("poses");
        assert_eq!(last.opacity, 0.);
        assert_eq!(last.shape.bounds.center(), viewer().bounds.center());
        assert!(last.shape.bounds.size.width < viewer().bounds.size.width);
    }

    #[test]
    fn reduced_motion_only_fades() {
        let mut zoom = Zoom::open(Some(thumbnail()), true);
        assert_eq!(zoom.pose(viewer()).shape, viewer());
        assert_eq!(zoom.pose(viewer()).opacity, 0.);
        let poses = run(&mut zoom);
        assert!(poses.iter().all(|pose| pose.shape == viewer()));
        assert_eq!(poses.last().expect("poses").opacity, 1.);

        zoom.close(Some(thumbnail()), true);
        let poses = run(&mut zoom);
        assert!(poses.iter().all(|pose| pose.shape == viewer()));
        assert_eq!(poses.last().expect("poses").opacity, 0.);
        assert!(zoom.closed());
    }
}
