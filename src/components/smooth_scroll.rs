//! Smooth vertical scrolling driven by `gpui-scroll`'s pure-Rust physics,
//! wrapping any `gpui-kit` scrollable element (`ListState`,
//! `UniformListScrollHandle`, or `ScrollHandle`).

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use gpui_kit::base::ScrollbarHandle;
use gpui_kit::{
    AnyElement, App, Bounds, DispatchPhase, Element, ElementId, EntityId, Global, GlobalElementId,
    Hitbox, HitboxBehavior, HitboxId, InspectorElementId, IntoElement, LayoutId, Pixels,
    ScrollDelta, ScrollEvent, Window, px,
};
use gpui_scroll::{ScrollPhysics, SmoothScrollConfig, WheelDelta};

use crate::settings::AppSettings;

/// Clamp per-frame `dt` so tab switches or pauses never leap across the list.
const MAX_FRAME_DT_SECS: f32 = 0.05;
/// Drift above this between what we applied and what the handle reports means
/// something outside `SmoothScroll` moved the list (a scrollbar drag, a
/// programmatic jump, or newly measured / prepended rows). Exceeds
/// `ListState`'s 1px snap-to-tail tolerance so tiny upward ticks don't cancel.
const EXTERNAL_DRIFT_PX: f32 = 2.0;

/// Default smooth-scroll feel for notched mouse wheels across Lemon.
///
/// Trackpad pixel gestures stay 1:1 via `direct_pixel_scroll(true)` so OS
/// inertia isn't doubled, while discrete wheel ticks (`ScrollDelta::Lines`)
/// glide smoothly with immediate direction reversal.
pub fn default_config() -> SmoothScrollConfig {
    SmoothScrollConfig::new()
        .with_line_height(48.0)
        .with_smoothing_half_life_secs(0.032)
        .with_stop_epsilon(0.35)
}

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

fn owns_scroll(hitbox: HitboxId, cx: &App) -> bool {
    cx.try_global::<SmoothScrollOwner>()
        .is_some_and(|owner| owner.0 == Some(hitbox))
}

fn max_scroll_extent(handle: &dyn ScrollbarHandle) -> Pixels {
    (handle.content_size().height - handle.viewport_bounds().size.height).max(px(0.))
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

type ScrollCallback = Rc<dyn Fn(&mut Window, &mut App)>;

/// Wraps a scrollable element (`list`, `uniform_list`, or `div().overflow_y_scroll()`)
/// to smoothly interpolate discrete mouse-wheel scrolling via `gpui-scroll`.
pub struct SmoothScroll {
    id: ElementId,
    handle: Rc<dyn ScrollbarHandle>,
    child: AnyElement,
    config: SmoothScrollConfig,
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
            config: default_config(),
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
    physics: ScrollPhysics,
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
    /// Smooth animation is now active; step on the next frame.
    Animate,
}

impl SmoothState {
    fn new(config: SmoothScrollConfig) -> Self {
        Self {
            physics: ScrollPhysics::new(config).with_direct_pixel_scroll(true),
            last_tick: None,
            last_applied: None,
            last_max: None,
            tick_scheduled: false,
        }
    }

    fn is_animating(&self) -> bool {
        self.physics.is_animating()
    }

    fn reset(&mut self) {
        self.physics.set_max_offset(0.0);
        self.physics.jump_to(0.0);
        self.last_tick = None;
        self.last_applied = None;
        self.last_max = None;
    }

    /// Reconciles `physics` with the handle's real offset and max extent.
    ///
    /// - When idle, snaps `physics` to the handle so external jumps are kept.
    /// - When animating and `actual` drifted while `max` also changed (e.g. a
    ///   `ListState` measured new rows or prepended history), preserves the
    ///   remaining scroll distance so the glide doesn't stutter.
    /// - When animating and `actual` jumped while `max` stayed fixed (e.g. a
    ///   scrollbar drag or `scroll_to_end`), cancels the glide so we never
    ///   fight the user.
    fn sync_external(&mut self, actual: f32, max: f32) {
        let max = max.max(0.0);
        let actual = actual.clamp(0.0, max);
        if !self.physics.is_animating() {
            self.physics.set_max_offset(max);
            self.physics.jump_to(actual);
            self.last_applied = None;
            self.last_max = Some(max);
            return;
        }

        let drift = self.last_applied.map_or(0.0, |applied| actual - applied);
        let max_changed = self
            .last_max
            .is_some_and(|prev_max| (max - prev_max).abs() > EXTERNAL_DRIFT_PX);

        if drift.abs() > EXTERNAL_DRIFT_PX {
            if max_changed {
                let remaining = self.physics.target() - self.physics.current();
                self.physics.set_max_offset(max);
                self.physics.jump_to(actual);
                self.physics.retarget((actual + remaining).clamp(0.0, max));
                self.last_applied = Some(actual);
                self.last_max = Some(max);
            } else {
                self.physics.set_max_offset(max);
                self.physics.jump_to(actual);
                self.last_applied = None;
                self.last_tick = None;
                self.last_max = Some(max);
            }
        } else {
            self.physics.set_max_offset(max);
            self.last_max = Some(max);
        }
    }

    fn on_wheel(
        &mut self,
        delta: WheelDelta,
        actual: f32,
        max: f32,
        reduce_motion: bool,
        now: Instant,
    ) -> WheelOutcome {
        let was_animating = self.physics.is_animating();
        self.sync_external(actual, max);
        let before_current = self.physics.current();
        let before_target = self.physics.target();
        let _overflow = self.physics.apply_wheel(delta);

        if reduce_motion {
            self.physics.settle_position();
        }

        if !self.physics.is_animating() {
            self.last_tick = None;
            self.last_applied = None;
            let next = self.physics.current();
            return if (next - before_current).abs() > f32::EPSILON {
                WheelOutcome::Immediate(next)
            } else {
                WheelOutcome::Noop
            };
        }

        if !was_animating {
            self.last_tick = Some(now);
            self.last_applied = Some(before_current);
            self.last_max = Some(max.max(0.0));
        }

        if (self.physics.target() - before_target).abs() > f32::EPSILON || self.is_animating() {
            WheelOutcome::Animate
        } else {
            WheelOutcome::Noop
        }
    }

    /// Advances an active smooth-scroll glide by elapsed time since the last
    /// tick. Returns `Some((new_offset, still_animating))` when the handle
    /// should be moved.
    fn advance(&mut self, actual: f32, max: f32, now: Instant) -> Option<(f32, bool)> {
        if !self.physics.is_animating() {
            return None;
        }
        self.sync_external(actual, max);
        if !self.physics.is_animating() {
            return None;
        }

        let dt = self.last_tick.replace(now).map_or(1.0 / 60.0, |prev| {
            now.saturating_duration_since(prev)
                .as_secs_f32()
                .min(MAX_FRAME_DT_SECS)
        });
        let still_animating = self.physics.step(dt);
        let next = self.physics.current();

        if still_animating {
            self.last_applied = Some(next);
            self.last_max = Some(max.max(0.0));
        } else {
            self.last_applied = None;
            self.last_tick = None;
            self.last_max = Some(max.max(0.0));
        }
        Some((next, still_animating))
    }
}

fn instant_scroll(cx: &App) -> bool {
    cx.reduce_motion() || AppSettings::try_get(cx).is_some_and(|s| !s.smooth_scroll)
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
    view: EntityId,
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
                s.physics.settle_position();
                let next = s.physics.current();
                s.last_tick = None;
                s.last_applied = None;
                (Some((next, false)), false)
            } else {
                let step = s.advance(actual, max, Instant::now());
                let cancelled = step.is_none();
                (step, cancelled)
            }
        };
        if let Some((next, still_animating)) = step {
            let mut offset = before;
            offset.y = px(-next);
            handle.set_offset(offset);
            cx.notify(view);
            if let Some(handler) = &on_scroll {
                handler(window, cx);
            }
            if still_animating {
                schedule_tick(state, handle, view, on_scroll, window);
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
        let config = self.config;
        let state = window.with_element_state(
            id.expect("SmoothScroll has an id"),
            |state: Option<Rc<RefCell<SmoothState>>>, _| {
                let state =
                    state.unwrap_or_else(|| Rc::new(RefCell::new(SmoothState::new(config))));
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
        let view = window.current_view();
        let on_scroll = self.on_scroll.clone();
        window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
            if phase != DispatchPhase::Capture
                || !hitbox.should_handle_scroll(window)
                || !owns_scroll(hitbox, cx)
            {
                return;
            }
            let Some(delta) = vertical_wheel_delta(event.delta) else {
                return;
            };
            let max = max_scroll_extent(handle.as_ref()).as_f32();
            if max <= 0.0 {
                state.borrow_mut().reset();
                return;
            }
            let before = handle.offset();
            let actual = (-before.y.as_f32()).max(0.0);
            let outcome =
                state
                    .borrow_mut()
                    .on_wheel(delta, actual, max, instant_scroll(cx), Instant::now());

            match outcome {
                WheelOutcome::Noop => {
                    if let Some(handler) = &on_scroll {
                        handler(window, cx);
                    }
                }
                WheelOutcome::Immediate(next) => {
                    cx.stop_propagation();
                    let mut offset = before;
                    offset.y = px(-next);
                    handle.set_offset(offset);
                    cx.notify(view);
                    if let Some(handler) = &on_scroll {
                        handler(window, cx);
                    }
                }
                WheelOutcome::Animate => {
                    cx.stop_propagation();
                    schedule_tick(
                        state.clone(),
                        handle.clone(),
                        view,
                        on_scroll.clone(),
                        window,
                    );
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use gpui_scroll::WheelDelta;

    use super::{SmoothState, WheelOutcome, default_config};

    #[test]
    fn mouse_wheel_glides_smoothly_to_target() {
        let t0 = Instant::now();
        let mut state = SmoothState::new(default_config());
        let outcome = state.on_wheel(WheelDelta::Lines(3.0), 0.0, 1000.0, false, t0);
        assert!(matches!(outcome, WheelOutcome::Animate));

        let mut offset = 0.0;
        let mut t = t0;
        let mut frames = 0;
        while let Some((next, animating)) = state.advance(offset, 1000.0, {
            t += Duration::from_millis(8);
            t
        }) {
            assert!(next >= offset, "offset should advance monotonically");
            offset = next;
            frames += 1;
            if !animating {
                break;
            }
            assert!(frames < 200, "smooth scroll did not settle");
        }
        assert!(frames > 5, "should interpolate across multiple frames");
        let expected = 3.0 * default_config().line_height;
        assert!((offset - expected).abs() < 0.5);
        assert!(!state.is_animating());
    }

    #[test]
    fn trackpad_pixels_apply_immediately_without_lag() {
        let t0 = Instant::now();
        let mut state = SmoothState::new(default_config());
        let outcome = state.on_wheel(WheelDelta::Pixels(42.0), 10.0, 500.0, false, t0);
        match outcome {
            WheelOutcome::Immediate(next) => assert!((next - 52.0).abs() < 1e-3),
            _ => panic!("expected immediate pixel scroll"),
        }
        assert!(!state.is_animating());
    }

    #[test]
    fn external_jump_with_fixed_height_cancels_glide() {
        let t0 = Instant::now();
        let mut state = SmoothState::new(default_config());
        let _ = state.on_wheel(WheelDelta::Lines(5.0), 0.0, 1000.0, false, t0);
        let (mid, animating) = state
            .advance(0.0, 1000.0, t0 + Duration::from_millis(16))
            .expect("first frame");
        assert!(animating && mid > 0.0);

        // User drags scrollbar to 800 while max_offset stayed 1000.
        let res = state.advance(800.0, 1000.0, t0 + Duration::from_millis(32));
        assert!(res.is_none());
        assert!(!state.is_animating());
        assert!((state.physics.current() - 800.0).abs() < 1e-3);
    }

    #[test]
    fn prepend_shifting_offset_and_max_preserves_glide() {
        let t0 = Instant::now();
        let mut state = SmoothState::new(default_config());
        // Scrolling up from 400 towards 220 (lines = -5 -> -180px).
        let _ = state.on_wheel(WheelDelta::Lines(-5.0), 400.0, 1000.0, false, t0);
        let (mid, animating) = state
            .advance(400.0, 1000.0, t0 + Duration::from_millis(16))
            .expect("first frame");
        assert!(animating && mid < 400.0);

        // Older messages prepend 500px of content above: both max and actual shift by +500.
        let remaining_before = state.physics.target() - state.physics.current();
        let (after, still) = state
            .advance(mid + 500.0, 1500.0, t0 + Duration::from_millis(32))
            .expect("should keep gliding");
        assert!(still);
        assert!(after < mid + 500.0, "should continue scrolling upward");
        assert!(
            ((state.physics.target() - (mid + 500.0)) - remaining_before).abs() < 1.0,
            "target should preserve remaining upward distance"
        );
    }

    #[test]
    fn reduced_motion_snaps_immediately() {
        let t0 = Instant::now();
        let mut state = SmoothState::new(default_config());
        let outcome = state.on_wheel(WheelDelta::Lines(3.0), 0.0, 1000.0, true, t0);
        let expected = 3.0 * default_config().line_height;
        match outcome {
            WheelOutcome::Immediate(next) => assert!((next - expected).abs() < 1e-3),
            _ => panic!("expected immediate snap under reduced motion"),
        }
        assert!(!state.is_animating());
    }

    #[test]
    fn scrolling_up_from_tail_escapes_one_pixel_snap_zone() {
        let t0 = Instant::now();
        let mut state = SmoothState::new(default_config());
        let max = 1000.0;
        let outcome = state.on_wheel(WheelDelta::Lines(-1.0), max, max, false, t0);
        assert!(matches!(outcome, WheelOutcome::Animate));

        let mut offset = max;
        let mut t = t0;
        for _ in 0..100 {
            t += Duration::from_millis(8);
            let Some((next, animating)) = state.advance(offset, max, t) else {
                break;
            };
            // Simulate `ListState::set_offset_from_scrollbar`'s 1px tail snap.
            offset = if next >= max - 1.0 { max } else { next };
            if !animating {
                break;
            }
        }
        let expected = max - default_config().line_height;
        assert!(
            (offset - expected).abs() < 0.5,
            "expected upward scroll to settle at {expected}, got {offset}",
        );
    }
}
