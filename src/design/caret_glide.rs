//! A text caret that glides to where it moves instead of jumping, smearing a
//! short fading trail behind it on the way, then blinks once it rests.
//!
//! This is the motion alone: feed it where the caret is each frame and it
//! says where to draw it, what trail to draw behind it, and whether to keep
//! asking for frames.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use gpui_kit::base::input::CursorBlink;
use gpui_kit::*;

/// How fast the caret settles, in radians per second: a critically damped
/// spring, so it eases out and lands without bouncing, about 90% of the way
/// in 100ms.
const STIFFNESS: f32 = 40.;
/// How close to the target, in pixels, counts as there.
const SETTLED_DISTANCE: f32 = 0.1;
/// How slow, in pixels per second, counts as still.
const SETTLED_SPEED: f32 = 4.;
/// The longest step one frame takes, so a stalled frame catches up without
/// overshooting.
const MAX_STEP: f32 = 0.1;
/// How long a trail sample lingers.
const TRAIL: Duration = Duration::from_millis(90);
/// The opacity of the newest trail sample, relative to the caret's.
const TRAIL_PEAK: f32 = 0.3;

/// One axis of the caret's motion: where it is drawn and how fast it moves.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Axis {
    at: f32,
    speed: f32,
}

impl Axis {
    fn still(at: f32) -> Self {
        Self { at, speed: 0. }
    }

    /// Moves `dt` seconds toward `to` along the exact critically damped
    /// curve, so the speed it had carries into a new target.
    fn toward(self, to: f32, dt: f32) -> Self {
        let off = self.at - to;
        let pull = self.speed + STIFFNESS * off;
        let decay = (-STIFFNESS * dt).exp();
        Self {
            at: to + (off + pull * dt) * decay,
            speed: (self.speed - STIFFNESS * pull * dt) * decay,
        }
    }

    fn settled(self, to: f32) -> bool {
        (self.at - to).abs() < SETTLED_DISTANCE && self.speed.abs() < SETTLED_SPEED
    }
}

/// Where the caret is drawn: its left edge, top and height. Its width stays
/// the target's.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Head {
    x: Axis,
    y: Axis,
    height: Axis,
}

impl Head {
    fn still(at: Bounds<Pixels>) -> Self {
        Self {
            x: Axis::still(f32::from(at.origin.x)),
            y: Axis::still(f32::from(at.origin.y)),
            height: Axis::still(f32::from(at.size.height)),
        }
    }

    fn bounds(&self, width: Pixels) -> Bounds<Pixels> {
        Bounds::new(
            point(px(self.x.at), px(self.y.at)),
            size(width, px(self.height.at)),
        )
    }
}

/// What to draw this frame.
#[derive(Clone, Debug, PartialEq)]
pub struct CaretFrame {
    pub caret: Bounds<Pixels>,
    /// Trail pieces behind the caret, oldest first, each with its opacity
    /// relative to the caret's.
    pub trail: Vec<(Bounds<Pixels>, f32)>,
    /// Whether the caret shows in its blink.
    pub visible: bool,
    /// Whether it is still moving or a trail is still fading, so the next
    /// frame should come right away.
    pub animating: bool,
    /// When idle, how long until the blink next flips.
    pub next_blink: Option<Duration>,
}

/// The caret's motion, kept across frames.
#[derive(Default)]
pub struct CaretGlide {
    head: Option<Head>,
    target: Option<Bounds<Pixels>>,
    /// The last frame of a glide under way, `None` at rest so the next glide
    /// starts from a standstill rather than from however long it rested.
    last_step: Option<Instant>,
    /// Where the caret was drawn on recent frames, oldest first.
    trail: VecDeque<(Bounds<Pixels>, Instant)>,
    /// When the caret last moved, which the blink counts from.
    active_at: Option<Instant>,
}

impl CaretGlide {
    /// Forgets where the caret was, so it next appears where it is instead
    /// of gliding in from where it was last seen.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Advances to `now` with the caret at `target`, in a field whose text is
    /// scrolled by `scroll`. The caret glides through the text, so scrolling
    /// carries it and its trail along rather than leaving them behind. Under
    /// `reduce_motion` the caret jumps.
    pub fn step(
        &mut self,
        target: Bounds<Pixels>,
        scroll: Point<Pixels>,
        now: Instant,
        reduce_motion: bool,
        blink: CursorBlink,
    ) -> CaretFrame {
        let target = shifted(target, -scroll);
        if self.target != Some(target) {
            self.target = Some(target);
            self.active_at = Some(now);
        }
        let dt = self
            .last_step
            .map_or(0., |last| (now - last).as_secs_f32().min(MAX_STEP));
        self.last_step = Some(now);

        let head = match self.head {
            Some(head) if !reduce_motion => {
                let (x, y, height) = (
                    f32::from(target.origin.x),
                    f32::from(target.origin.y),
                    f32::from(target.size.height),
                );
                let next = Head {
                    x: head.x.toward(x, dt),
                    y: head.y.toward(y, dt),
                    height: head.height.toward(height, dt),
                };
                if next.x.settled(x) && next.y.settled(y) && next.height.settled(height) {
                    Head::still(target)
                } else {
                    next
                }
            }
            _ => Head::still(target),
        };
        let moving = head != Head::still(target);
        self.head = Some(head);
        if !moving {
            self.last_step = None;
        }
        let caret = head.bounds(target.size.width);

        self.trail.retain(|(_, at)| now - *at < TRAIL);
        if reduce_motion {
            self.trail.clear();
        }
        let trail = trail_pieces(&self.trail, caret, now);
        if moving {
            self.trail.push_back((caret, now));
            self.active_at = Some(now);
        }

        let since = now - self.active_at.unwrap_or(now);
        let (visible, next_blink) = blink_phase(since, blink);
        CaretFrame {
            caret: shifted(caret, scroll),
            trail: trail
                .into_iter()
                .map(|(piece, opacity)| (shifted(piece, scroll), opacity))
                .collect(),
            visible: visible || moving,
            animating: moving || !self.trail.is_empty(),
            next_blink: next_blink.filter(|_| !moving),
        }
    }
}

fn shifted(bounds: Bounds<Pixels>, by: Point<Pixels>) -> Bounds<Pixels> {
    Bounds::new(bounds.origin + by, bounds.size)
}

/// The smear between each pair of consecutive positions, ending at the
/// caret. Positions level with each other join into a band; while the caret
/// slides between lines each leaves only a ghost caret where it was.
fn trail_pieces(
    samples: &VecDeque<(Bounds<Pixels>, Instant)>,
    caret: Bounds<Pixels>,
    now: Instant,
) -> Vec<(Bounds<Pixels>, f32)> {
    let ends = samples
        .iter()
        .map(|(bounds, _)| *bounds)
        .skip(1)
        .chain([caret]);
    samples
        .iter()
        .zip(ends)
        .map(|(&(from, at), to)| {
            let fade = 1. - (now - at).as_secs_f32() / TRAIL.as_secs_f32();
            let level = from.origin.y == to.origin.y && from.size.height == to.size.height;
            let piece = if level { from.union(&to) } else { from };
            (piece, TRAIL_PEAK * fade.max(0.).powi(2))
        })
        .collect()
}

/// Whether the caret shows `since` its last move, and how long until that
/// flips. It holds for one interval after moving, then blinks.
fn blink_phase(since: Duration, blink: CursorBlink) -> (bool, Option<Duration>) {
    let Some(interval) = blink.interval() else {
        return (true, None);
    };
    if blink.idle_timeout().is_some_and(|idle| since >= idle) {
        return (true, None);
    }
    let phase = since.as_nanos() / interval.as_nanos();
    let next = interval * (phase as u32 + 1) - since;
    (phase.is_multiple_of(2), Some(next))
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use gpui_kit::{Bounds, Pixels, Point, point, px, size};

    use super::{CaretFrame, CaretGlide, CursorBlink, TRAIL_PEAK};

    const FRAME: Duration = Duration::from_millis(7);
    const ORIGIN: Point<Pixels> = Point {
        x: px(0.),
        y: px(0.),
    };

    fn caret_at(x: f32, y: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(2.), px(20.)))
    }

    fn blinking() -> CursorBlink {
        CursorBlink::blinking(Duration::from_millis(500))
    }

    /// Steps frame by frame toward `target` from `start`, returning every
    /// frame until the glide stops asking for more.
    fn glide(
        glide: &mut CaretGlide,
        target: Bounds<Pixels>,
        start: Instant,
    ) -> (Vec<CaretFrame>, Instant) {
        let mut now = start;
        let mut frames = Vec::new();
        loop {
            let frame = glide.step(target, ORIGIN, now, false, blinking());
            let done = !frame.animating;
            frames.push(frame);
            if done || frames.len() > 1000 {
                return (frames, now);
            }
            now += FRAME;
        }
    }

    #[test]
    fn the_first_position_shows_at_once() {
        let mut caret = CaretGlide::default();
        let frame = caret.step(caret_at(40., 0.), ORIGIN, Instant::now(), false, blinking());
        assert_eq!(frame.caret, caret_at(40., 0.));
        assert!(frame.trail.is_empty() && !frame.animating && frame.visible);
    }

    #[test]
    fn a_move_glides_there_without_overshooting_and_lands_exactly() {
        let mut caret = CaretGlide::default();
        let start = Instant::now();
        caret.step(caret_at(0., 0.), ORIGIN, start, false, blinking());
        let (frames, end) = glide(&mut caret, caret_at(100., 0.), start + FRAME);

        let xs: Vec<f32> = frames.iter().map(|f| f32::from(f.caret.origin.x)).collect();
        assert!(xs.windows(2).all(|w| w[0] <= w[1]), "moves only forward");
        assert!(xs.iter().all(|&x| x <= 100.), "never overshoots");
        assert!(xs[2] > 0. && xs[2] < 100., "is part way after a few frames");
        assert_eq!(frames.last().unwrap().caret, caret_at(100., 0.));
        assert!(end - start < Duration::from_millis(400), "settles quickly");
        assert!(frames.iter().all(|f| f.visible), "stays solid while moving");
    }

    #[test]
    fn a_glide_after_a_long_rest_still_starts_gently() {
        let mut caret = CaretGlide::default();
        let start = Instant::now();
        caret.step(caret_at(0., 0.), ORIGIN, start, false, blinking());
        let later = start + Duration::from_secs(3);
        caret.step(caret_at(100., 0.), ORIGIN, later, false, blinking());
        let frame = caret.step(caret_at(100., 0.), ORIGIN, later + FRAME, false, blinking());
        let x = f32::from(frame.caret.origin.x);
        assert!(x > 0. && x < 50., "eases out of rest: {x}");
    }

    #[test]
    fn retargeting_mid_glide_keeps_going_smoothly() {
        let mut caret = CaretGlide::default();
        let start = Instant::now();
        caret.step(caret_at(0., 0.), ORIGIN, start, false, blinking());
        let mut now = start;
        let mut last = 0.;
        for _ in 0..4 {
            now += FRAME;
            last = f32::from(
                caret
                    .step(caret_at(50., 0.), ORIGIN, now, false, blinking())
                    .caret
                    .origin
                    .x,
            );
        }
        now += FRAME;
        let next = caret.step(caret_at(60., 0.), ORIGIN, now, false, blinking());
        let x = f32::from(next.caret.origin.x);
        assert!(x > last && x < 60., "carries on from where it was");
    }

    #[test]
    fn a_fast_move_leaves_a_trail_that_fades_out() {
        let mut caret = CaretGlide::default();
        let start = Instant::now();
        caret.step(caret_at(0., 0.), ORIGIN, start, false, blinking());
        let (frames, _) = glide(&mut caret, caret_at(200., 0.), start + FRAME);

        let mid = &frames[3];
        assert!(!mid.trail.is_empty());
        assert!(mid.trail.iter().all(|(_, a)| *a > 0. && *a <= TRAIL_PEAK));
        let behind = mid
            .trail
            .iter()
            .all(|(piece, _)| piece.left() <= mid.caret.left());
        assert!(behind, "the trail lies behind the caret");
        let alphas: Vec<f32> = mid.trail.iter().map(|(_, a)| *a).collect();
        assert!(alphas.windows(2).all(|w| w[0] <= w[1]), "older is fainter");

        let last = frames.last().unwrap();
        assert!(last.trail.is_empty() && !last.animating);
    }

    #[test]
    fn a_trail_across_lines_leaves_ghosts_not_a_band() {
        let mut caret = CaretGlide::default();
        let start = Instant::now();
        caret.step(caret_at(100., 0.), ORIGIN, start, false, blinking());
        let (frames, _) = glide(&mut caret, caret_at(0., 200.), start + FRAME);
        let tallest = frames
            .iter()
            .flat_map(|f| f.trail.iter())
            .map(|(piece, _)| f32::from(piece.size.height))
            .fold(0., f32::max);
        assert!(tallest <= 20.5, "pieces stay one caret tall: {tallest}");
    }

    #[test]
    fn scrolling_carries_a_resting_caret_with_the_text() {
        let mut caret = CaretGlide::default();
        let start = Instant::now();
        caret.step(caret_at(10., 100.), ORIGIN, start, false, blinking());
        let scrolled = Point {
            x: px(0.),
            y: px(-40.),
        };
        let frame = caret.step(
            caret_at(10., 60.),
            scrolled,
            start + FRAME,
            false,
            blinking(),
        );
        assert_eq!(frame.caret, caret_at(10., 60.));
        assert!(!frame.animating && frame.trail.is_empty());
    }

    #[test]
    fn reduce_motion_jumps() {
        let mut caret = CaretGlide::default();
        let start = Instant::now();
        caret.step(caret_at(0., 0.), ORIGIN, start, true, blinking());
        let frame = caret.step(caret_at(100., 0.), ORIGIN, start + FRAME, true, blinking());
        assert_eq!(frame.caret, caret_at(100., 0.));
        assert!(frame.trail.is_empty() && !frame.animating);
    }

    #[test]
    fn a_reset_caret_appears_where_it_is() {
        let mut caret = CaretGlide::default();
        let start = Instant::now();
        caret.step(caret_at(0., 0.), ORIGIN, start, false, blinking());
        caret.reset();
        let frame = caret.step(caret_at(100., 0.), ORIGIN, start + FRAME, false, blinking());
        assert_eq!(frame.caret, caret_at(100., 0.));
        assert!(!frame.animating);
    }

    #[test]
    fn a_resting_caret_holds_then_blinks() {
        let mut caret = CaretGlide::default();
        let start = Instant::now();
        let at = |ms| {
            let now = start + Duration::from_millis(ms);
            (now, caret_at(10., 0.))
        };
        let (now, target) = at(0);
        let first = caret.step(target, ORIGIN, now, false, blinking());
        assert!(first.visible);
        assert_eq!(first.next_blink, Some(Duration::from_millis(500)));
        let (now, target) = at(600);
        let off = caret.step(target, ORIGIN, now, false, blinking());
        assert!(!off.visible);
        assert_eq!(off.next_blink, Some(Duration::from_millis(400)));
        let (now, target) = at(1200);
        assert!(caret.step(target, ORIGIN, now, false, blinking()).visible);
    }

    #[test]
    fn a_steady_policy_never_blinks() {
        let mut caret = CaretGlide::default();
        let start = Instant::now();
        caret.step(
            caret_at(10., 0.),
            ORIGIN,
            start,
            false,
            CursorBlink::steady(),
        );
        let later = start + Duration::from_millis(700);
        let frame = caret.step(
            caret_at(10., 0.),
            ORIGIN,
            later,
            false,
            CursorBlink::steady(),
        );
        assert!(frame.visible && frame.next_blink.is_none());
    }
}
