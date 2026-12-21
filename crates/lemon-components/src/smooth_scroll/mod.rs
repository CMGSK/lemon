//! Smooth vertical scrolling for any `gpui-kit` scrollable element
//! (`ListState`, `UniformListScrollHandle`, or `ScrollHandle`).
//!
//! Wheel notches glide along a short ease-out [`Curve`] that never slows when
//! more notches arrive, stepped by whole display frames ([`Cadence`])
//! and drawn on whole device pixels, so motion is even and text stays crisp.
//! Trackpads already scroll smoothly and move 1:1.

mod cadence;
mod curve;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use gpui_kit::base::ScrollbarHandle;
use gpui_kit::{
    AnyElement, App, Bounds, DispatchPhase, Element, ElementId, Global, GlobalElementId, Hitbox,
    HitboxBehavior, HitboxId, InspectorElementId, IntoElement, LayoutId, Pixels, ScrollDelta,
    ScrollEvent, Window, px,
};

use cadence::Cadence;
use curve::Curve;

/// How far one wheel notch scrolls.
const LINE_HEIGHT: f32 = 48.;
/// Drift above this between what we applied and what the handle reports means
/// something outside `SmoothScroll` moved the list (a scrollbar drag, a
/// programmatic jump, or newly measured / prepended rows). Exceeds
/// `ListState`'s 1px snap-to-tail tolerance so tiny upward ticks don't cancel.
const EXTERNAL_DRIFT_PX: f32 = 2.0;
/// How far past an edge the wheel may aim, in notches of [`LINE_HEIGHT`].
/// Spinning into the top while older history loads keeps that intent, so the
/// glide carries on into the new rows instead of stopping at the seam.
const EDGE_CARRY_LINES: f32 = 9.;

/// Which `SmoothScroll` under the pointer owns the current wheel event.
///
/// Capture listeners run outside-in, so each wrapper that can scroll writes
/// itself here before painting its children; the innermost wrapper wins and
/// runs first in the post-child capture listener.
#[derive(Default)]
struct SmoothScrollOwner(Option<HitboxId>);

impl Global for SmoothScrollOwner {}

fn claim_scroll(hitbox: HitboxId, cx: &mut App) {
    cx.default_global::<SmoothScrollOwner>().0 = Some(hitbox);
}

fn claimed_scroll(cx: &App) -> Option<HitboxId> {
    cx.try_global::<SmoothScrollOwner>()
        .and_then(|owner| owner.0)
}

/// Clears the claim once its owner handled the event, so the next event starts
/// unclaimed.
fn release_scroll(cx: &mut App) {
    cx.default_global::<SmoothScrollOwner>().0 = None;
}

fn max_scroll_extent(handle: &dyn ScrollbarHandle) -> Pixels {
    (handle.content_size().height - handle.viewport_bounds().size.height).max(px(0.))
}

/// Vertical wheel input, positive downward.
#[derive(Clone, Copy, Debug)]
enum WheelDelta {
    /// Notches of a mouse wheel.
    Lines(f32),
    /// A trackpad's own smooth pixels.
    Pixels(f32),
}

fn vertical_wheel_delta(delta: ScrollDelta) -> Option<WheelDelta> {
    match delta {
        ScrollDelta::Lines(p) if p.y != 0. && p.y.abs() >= p.x.abs() => {
            Some(WheelDelta::Lines(-p.y))
        }
        ScrollDelta::Pixels(p) if p.y != px(0.) && p.y.abs() >= p.x.abs() => {
            Some(WheelDelta::Pixels(-p.y.as_f32()))
        }
        _ => None,
    }
}

/// Rounds `offset` to the nearest device pixel, so glyphs never land between
/// pixels mid-glide.
fn snap_to_device(offset: f32, scale: f32) -> f32 {
    if scale > 0. {
        (offset * scale).round() / scale
    } else {
        offset.round()
    }
}

type ScrollCallback = Rc<dyn Fn(&mut Window, &mut App)>;

/// Wraps a scrollable element (`list`, `uniform_list`, or `div().overflow_y_scroll()`)
/// to glide discrete mouse-wheel scrolling.
pub struct SmoothScroll {
    id: ElementId,
    handle: Rc<dyn ScrollbarHandle>,
    child: AnyElement,
    on_scroll: Option<ScrollCallback>,
}

impl SmoothScroll {
    pub fn new<H: ScrollbarHandle + Clone>(
        id: impl Into<ElementId>,
        handle: &H,
        child: impl IntoElement,
    ) -> Self {
        Self {
            id: id.into(),
            handle: Rc::new(handle.clone()),
            child: child.into_any_element(),
            on_scroll: None,
        }
    }

    /// Runs after the handle's offset changes from wheel input or an animation
    /// step, deferred out of prepaint so observers can safely mutate entities.
    pub fn on_scroll(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_scroll = Some(Rc::new(handler));
        self
    }
}

struct SmoothState {
    /// The glide in flight, if any.
    glide: Option<Curve>,
    /// Where the wheel is aiming, unclamped by up to [`EDGE_CARRY_LINES`]
    /// past either edge. The glide heads for this clamped to the content.
    wanted: f32,
    /// Where the list rests while no glide runs.
    resting: f32,
    max: f32,
    cadence: Cadence,
    last_tick: Option<Instant>,
    /// Positive top-down pixel offset we last wrote to the handle.
    last_applied: Option<f32>,
    /// `max_scroll_extent` when we last synced or wrote to the handle.
    last_max: Option<f32>,
    /// Guards against scheduling more than one `on_next_frame` pump at a time.
    tick_scheduled: bool,
}

enum WheelOutcome {
    /// Already at the edge and idle; nothing to draw.
    Noop,
    /// Immediate offset update (trackpad pixel scroll or reduced motion).
    Immediate(f32),
    /// A glide is now running; step it on the next frame.
    Animate,
}

impl SmoothState {
    fn new() -> Self {
        Self {
            glide: None,
            wanted: 0.,
            resting: 0.,
            max: 0.,
            cadence: Cadence::new(),
            last_tick: None,
            last_applied: None,
            last_max: None,
            tick_scheduled: false,
        }
    }

    fn is_animating(&self) -> bool {
        self.glide.is_some()
    }

    fn current(&self) -> f32 {
        self.glide.map_or(self.resting, |glide| glide.position())
    }

    fn reset(&mut self) {
        self.stop_at(0.);
        self.max = 0.;
        self.last_max = None;
    }

    /// Ends any glide with the list resting at `offset`.
    fn stop_at(&mut self, offset: f32) {
        self.glide = None;
        self.resting = offset;
        self.last_tick = None;
        self.last_applied = None;
    }

    /// Jumps a running glide to where it was headed.
    fn settle(&mut self) {
        if let Some(glide) = self.glide {
            self.stop_at(glide.target());
        }
    }

    /// Reconciles the glide with the handle's real offset and max extent.
    ///
    /// - When idle, follows the handle so external jumps are kept.
    /// - When gliding and `actual` drifted while `max` also changed (e.g. a
    ///   `ListState` measured new rows or prepended history), shifts the glide
    ///   with the content so it carries on without a stutter.
    /// - When gliding and `actual` jumped while `max` stayed fixed (e.g. a
    ///   scrollbar drag or `scroll_to_end`), cancels the glide so we never
    ///   fight the user.
    fn sync_external(&mut self, actual: f32, max: f32) {
        let max = max.max(0.);
        let actual = actual.clamp(0., max);
        let max_changed = self
            .last_max
            .is_some_and(|prev| (max - prev).abs() > EXTERNAL_DRIFT_PX);
        self.max = max;
        self.last_max = Some(max);
        let Some(glide) = self.glide.as_mut() else {
            self.resting = actual;
            self.last_applied = None;
            return;
        };
        let drift = self.last_applied.map_or(0., |applied| actual - applied);
        if drift.abs() > EXTERNAL_DRIFT_PX {
            if max_changed {
                glide.shift(drift);
                self.wanted += drift;
                self.last_applied = Some(actual);
            } else {
                self.stop_at(actual);
                return;
            }
        }
        let aim = self.wanted.clamp(0., max);
        if (aim - glide.target()).abs() > f32::EPSILON {
            *glide = glide.retarget(aim);
        }
    }

    fn on_wheel(
        &mut self,
        delta: WheelDelta,
        actual: f32,
        max: f32,
        reduce_motion: bool,
    ) -> WheelOutcome {
        self.sync_external(actual, max);
        let current = self.current();
        let notches = match delta {
            WheelDelta::Pixels(pixels) => {
                let next = (current + pixels).clamp(0., self.max);
                self.stop_at(next);
                return if (next - current).abs() > f32::EPSILON {
                    WheelOutcome::Immediate(next)
                } else {
                    WheelOutcome::Noop
                };
            }
            WheelDelta::Lines(notches) => notches,
        };
        let from = if self.glide.is_some() {
            self.wanted
        } else {
            current
        };
        let carry = EDGE_CARRY_LINES * LINE_HEIGHT;
        self.wanted = (from + notches * LINE_HEIGHT).clamp(-carry, self.max + carry);
        let target = self.wanted.clamp(0., self.max);
        if reduce_motion {
            self.stop_at(target);
            return if (target - current).abs() > f32::EPSILON {
                WheelOutcome::Immediate(target)
            } else {
                WheelOutcome::Noop
            };
        }
        match self.glide {
            Some(glide) if glide.target() == target => WheelOutcome::Noop,
            Some(glide) => {
                self.glide = Some(glide.retarget(target));
                WheelOutcome::Animate
            }
            None if (target - current).abs() <= f32::EPSILON => WheelOutcome::Noop,
            None => {
                self.glide = Some(Curve::new(current, target));
                self.last_tick = None;
                self.last_applied = Some(current);
                WheelOutcome::Animate
            }
        }
    }

    /// Advances the glide by the display frames since the last tick, on whole
    /// device pixels at `scale`. Returns
    /// `Some((new_offset, still_animating))` when the handle should move.
    fn advance(&mut self, actual: f32, max: f32, scale: f32, now: Instant) -> Option<(f32, bool)> {
        self.glide.as_ref()?;
        self.sync_external(actual, max);
        let glide = self.glide.as_mut()?;
        let dt = self.cadence.step(self.last_tick.replace(now), now);
        let still_animating = glide.advance(dt);
        let next = snap_to_device(glide.position(), scale).clamp(0., self.max);
        if still_animating {
            self.last_applied = Some(next);
        } else {
            self.stop_at(next);
        }
        Some((next, still_animating))
    }
}

/// Whether wheel notches glide. They do until this says otherwise.
struct Enabled(bool);

impl Global for Enabled {}

/// Turns gliding on or off. Off, or with reduced motion, each notch jumps.
pub fn set_enabled(enabled: bool, cx: &mut App) {
    cx.set_global(Enabled(enabled));
}

fn instant_scroll(cx: &App) -> bool {
    cx.reduce_motion() || cx.try_global::<Enabled>().is_some_and(|on| !on.0)
}

/// Drives smooth scrolling from `window.on_next_frame` instead of calling
/// `window.request_animation_frame` inside `prepaint`.
///
/// That keeps `gpui-fast`'s `owner_animating` false AND updates the scroll
/// handle before `take_offsets_set()` runs at frame start, so `gpui-fast`
/// composites the GPU-cached scroll layer instead of re-laying out and
/// repainting every row on every scroll frame.
fn schedule_tick(
    state: Rc<RefCell<SmoothState>>,
    handle: Rc<dyn ScrollbarHandle>,
    on_scroll: Option<ScrollCallback>,
    window: &Window,
) {
    if state.borrow().tick_scheduled {
        return;
    }
    state.borrow_mut().tick_scheduled = true;
    window.on_next_frame(move |window, cx| {
        let before = handle.offset();
        let actual = (-before.y.as_f32()).max(0.0);
        let max = max_scroll_extent(handle.as_ref()).as_f32();
        let (step, cancelled) = {
            let mut s = state.borrow_mut();
            s.tick_scheduled = false;
            if !s.is_animating() {
                (None, false)
            } else if instant_scroll(cx) {
                s.sync_external(actual, max);
                s.settle();
                let next = s.current();
                (Some((next, false)), false)
            } else {
                let step = s.advance(actual, max, window.scale_factor(), Instant::now());
                let cancelled = step.is_none();
                (step, cancelled)
            }
        };
        if let Some((next, still_animating)) = step {
            let mut offset = before;
            offset.y = px(-next);
            handle.set_offset(offset);
            // Refresh the window without dirtying the enclosing view so
            // `gpui-fast` composites its scroll layer instead of rebuilding
            // the entire parent element tree at 60-144 Hz.
            window.refresh();
            if let Some(handler) = &on_scroll {
                handler(window, cx);
            }
            if still_animating {
                schedule_tick(state, handle, on_scroll, window);
            }
        } else if cancelled && let Some(handler) = &on_scroll {
            handler(window, cx);
        }
    });
}

pub struct SmoothScrollPrepaint {
    state: Rc<RefCell<SmoothState>>,
    hitbox: Hitbox,
}

impl Element for SmoothScroll {
    type RequestLayoutState = ();
    type PrepaintState = SmoothScrollPrepaint;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> SmoothScrollPrepaint {
        let state = window.with_element_state(
            id.expect("SmoothScroll has an id"),
            |state: Option<Rc<RefCell<SmoothState>>>, _| {
                let state = state.unwrap_or_else(|| Rc::new(RefCell::new(SmoothState::new())));
                (state.clone(), state)
            },
        );
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        self.child.prepaint(window, cx);
        SmoothScrollPrepaint { state, hitbox }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        prepaint: &mut SmoothScrollPrepaint,
        window: &mut Window,
        cx: &mut App,
    ) {
        // Outer-to-inner claim in Capture phase so nested scroll areas win.
        {
            let hitbox = prepaint.hitbox.id;
            let handle = self.handle.clone();
            window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture
                    && hitbox.should_handle_scroll(window)
                    && vertical_wheel_delta(event.delta).is_some()
                    && max_scroll_extent(handle.as_ref()) > px(0.)
                {
                    claim_scroll(hitbox, cx);
                }
            });
        }

        self.child.paint(window, cx);

        // Registered after children so inner scroll areas act first.
        let state = prepaint.state.clone();
        let hitbox = prepaint.hitbox.id;
        let handle = self.handle.clone();
        let on_scroll = self.on_scroll.clone();
        window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
            if phase != DispatchPhase::Capture || !hitbox.should_handle_scroll(window) {
                return;
            }
            let Some(delta) = vertical_wheel_delta(event.delta) else {
                return;
            };
            // A vertical wheel under a wrapper is never left to the wrapped
            // element: a `List` notifies its view on every wheel event, even
            // one that can't move it, and that redraw during gpui-fast's hover
            // freeze hides the hovered row. So the owner takes the event, and
            // when nothing under the pointer can scroll the innermost wrapper
            // swallows it.
            match claimed_scroll(cx) {
                Some(owner) if owner == hitbox => release_scroll(cx),
                Some(_) => return,
                None => {
                    cx.stop_propagation();
                    return;
                }
            }
            cx.stop_propagation();
            let max = max_scroll_extent(handle.as_ref()).as_f32();
            if max <= 0.0 {
                state.borrow_mut().reset();
                return;
            }
            let before = handle.offset();
            let actual = (-before.y.as_f32()).max(0.0);
            let outcome = state
                .borrow_mut()
                .on_wheel(delta, actual, max, instant_scroll(cx));

            match outcome {
                WheelOutcome::Noop => {
                    if let Some(handler) = &on_scroll {
                        handler(window, cx);
                    }
                }
                WheelOutcome::Immediate(next) => {
                    let mut offset = before;
                    offset.y = px(-next);
                    handle.set_offset(offset);
                    window.refresh();
                    if let Some(handler) = &on_scroll {
                        handler(window, cx);
                    }
                }
                WheelOutcome::Animate => {
                    schedule_tick(state.clone(), handle.clone(), on_scroll.clone(), window);
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::{LINE_HEIGHT, SmoothState, WheelDelta, WheelOutcome, instant_scroll, set_enabled};

    const FRAME: Duration = Duration::from_micros(6944);

    /// Runs a glide to rest, feeding back what the handle would report.
    fn glide_to_rest(state: &mut SmoothState, mut offset: f32, max: f32, scale: f32) -> Vec<f32> {
        let mut t = Instant::now();
        let mut path = Vec::new();
        for _ in 0..200 {
            t += FRAME;
            let Some((next, animating)) = state.advance(offset, max, scale, t) else {
                break;
            };
            offset = next;
            path.push(next);
            if !animating {
                break;
            }
        }
        path
    }

    #[test]
    fn mouse_wheel_glides_to_target_and_stops_cleanly() {
        let mut state = SmoothState::new();
        let outcome = state.on_wheel(WheelDelta::Lines(3.), 0., 1000., false);
        assert!(matches!(outcome, WheelOutcome::Animate));
        let path = glide_to_rest(&mut state, 0., 1000., 1.);
        assert!(path.len() > 5, "should glide across several frames");
        assert!(
            path.len() < 40,
            "should land within ~250ms, took {} frames",
            path.len()
        );
        assert!(path.windows(2).all(|pair| pair[1] >= pair[0]));
        assert_eq!(*path.last().unwrap(), 3. * LINE_HEIGHT);
        assert!(!state.is_animating());
    }

    #[test]
    fn every_frame_lands_on_a_device_pixel() {
        for scale in [1., 1.5, 2.] {
            let mut state = SmoothState::new();
            let _ = state.on_wheel(WheelDelta::Lines(2.), 0., 1000., false);
            let path = glide_to_rest(&mut state, 0., 1000., scale);
            assert!(
                path.iter()
                    .all(|&p| ((p * scale) - (p * scale).round()).abs() < 1e-3),
                "off-pixel offset at scale {scale}: {path:?}"
            );
        }
    }

    #[test]
    fn notches_mid_glide_keep_moving_forward() {
        let mut state = SmoothState::new();
        let _ = state.on_wheel(WheelDelta::Lines(1.), 0., 2000., false);
        let mut offset = 0.;
        let mut t = Instant::now();
        let mut path = Vec::new();
        for frame in 0..120 {
            if frame % 4 == 0 && frame < 24 {
                let _ = state.on_wheel(WheelDelta::Lines(1.), offset, 2000., false);
            }
            t += FRAME;
            let Some((next, animating)) = state.advance(offset, 2000., 1., t) else {
                break;
            };
            offset = next;
            path.push(next);
            if !animating {
                break;
            }
        }
        assert!(path.windows(2).all(|pair| pair[1] >= pair[0]), "{path:?}");
        assert_eq!(*path.last().unwrap(), 7. * LINE_HEIGHT);
    }

    #[test]
    fn trackpad_pixels_apply_immediately_without_lag() {
        let mut state = SmoothState::new();
        let outcome = state.on_wheel(WheelDelta::Pixels(42.), 10., 500., false);
        match outcome {
            WheelOutcome::Immediate(next) => assert!((next - 52.).abs() < 1e-3),
            _ => panic!("expected immediate pixel scroll"),
        }
        assert!(!state.is_animating());
    }

    #[test]
    fn external_jump_with_fixed_height_cancels_glide() {
        let t0 = Instant::now();
        let mut state = SmoothState::new();
        let _ = state.on_wheel(WheelDelta::Lines(5.), 0., 1000., false);
        let (mid, animating) = state
            .advance(0., 1000., 1., t0 + FRAME)
            .expect("first frame");
        assert!(animating && mid > 0.);

        // User drags scrollbar to 800 while max stayed 1000.
        let res = state.advance(800., 1000., 1., t0 + FRAME * 2);
        assert!(res.is_none());
        assert!(!state.is_animating());
        assert!((state.current() - 800.).abs() < 1e-3);
    }

    #[test]
    fn prepend_shifting_offset_and_max_preserves_glide() {
        let t0 = Instant::now();
        let mut state = SmoothState::new();
        let _ = state.on_wheel(WheelDelta::Lines(-5.), 400., 1000., false);
        let (mid, animating) = state
            .advance(400., 1000., 1., t0 + FRAME)
            .expect("first frame");
        assert!(animating && mid < 400.);
        let remaining = state.glide.unwrap().target() - mid;

        // Older messages prepend 500px above: both max and actual shift by +500.
        let (after, still) = state
            .advance(mid + 500., 1500., 1., t0 + FRAME * 2)
            .expect("should keep gliding");
        assert!(still);
        assert!(after < mid + 500., "should continue scrolling upward");
        let target = state.glide.unwrap().target();
        assert!(((target - (mid + 500.)) - remaining).abs() < 1.);
    }

    #[test]
    fn spinning_into_the_top_carries_on_into_prepended_history() {
        let t0 = Instant::now();
        let mut state = SmoothState::new();
        // Four notches up from 100px: the wheel aims well past the top.
        let _ = state.on_wheel(WheelDelta::Lines(-4.), 100., 1000., false);
        let (mid, _) = state
            .advance(100., 1000., 1., t0 + FRAME)
            .expect("first frame");
        assert_eq!(state.glide.unwrap().target(), 0.);

        // Older history lands 2000px above mid-glide.
        let (after, still) = state
            .advance(mid + 2000., 3000., 1., t0 + FRAME * 2)
            .expect("should keep gliding");
        assert!(still);
        let target = state.glide.unwrap().target();
        assert!(
            (target - (2000. - (4. * LINE_HEIGHT - 100.))).abs() < 1.,
            "should keep the notches past the old top, aiming at {target}"
        );
        assert!(after < mid + 2000.);
    }

    #[test]
    fn reduced_motion_snaps_immediately() {
        let mut state = SmoothState::new();
        let outcome = state.on_wheel(WheelDelta::Lines(3.), 0., 1000., true);
        match outcome {
            WheelOutcome::Immediate(next) => assert!((next - 3. * LINE_HEIGHT).abs() < 1e-3),
            _ => panic!("expected immediate snap under reduced motion"),
        }
        assert!(!state.is_animating());
    }

    #[test]
    fn scrolling_up_from_tail_escapes_one_pixel_snap_zone() {
        let mut state = SmoothState::new();
        let max = 1000.;
        let outcome = state.on_wheel(WheelDelta::Lines(-1.), max, max, false);
        assert!(matches!(outcome, WheelOutcome::Animate));

        let mut offset = max;
        let mut t = Instant::now();
        for _ in 0..100 {
            t += FRAME;
            let Some((next, animating)) = state.advance(offset, max, 1., t) else {
                break;
            };
            // Simulate `ListState::set_offset_from_scrollbar`'s 1px tail snap.
            offset = if next >= max - 1. { max } else { next };
            if !animating {
                break;
            }
        }
        assert!(
            (offset - (max - LINE_HEIGHT)).abs() < 0.5,
            "settled at {offset}"
        );
    }

    #[gpui_kit::test]
    fn wheel_notches_jump_when_gliding_is_off_or_motion_is_reduced(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        cx.update(|cx| {
            assert!(!instant_scroll(cx), "glides by default");
            set_enabled(false, cx);
            assert!(instant_scroll(cx));
            set_enabled(true, cx);
            assert!(!instant_scroll(cx));
            cx.set_reduce_motion(true);
            assert!(instant_scroll(cx));
        });
    }
}
