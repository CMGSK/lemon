//! Lemon's motion: shared timings and the few shapes every transition takes.
//! Everything eases through gpui-base's `transition` and `Presence`, so the
//! "transitions" setting (reduce motion) settles them all at once.
//!
//! Animating parts belong in leaf views or rows. A running transition marks
//! its view as animating, and on the chat view that turns off the GPU scroll
//! layer.

use std::time::{Duration, Instant};

use gpui_kit::base::motion::{Presence, ReducedMotion, Transition, transition};
use gpui_kit::*;

mod glide;
mod zoom;

pub use glide::Glide;
pub use zoom::{Pose, Shape, Zoom};

/// Hover and press color fades.
pub const QUICK: Duration = Duration::from_millis(120);
/// Fades, pops and short slides.
pub const STANDARD: Duration = Duration::from_millis(180);
/// Size changes: folds, panels growing in.
pub const EXPRESSIVE: Duration = Duration::from_millis(240);

/// A hover listener [`HoverFade::track`] runs after its own.
pub type OnHover = Box<dyn Fn(&bool, &mut Window, &mut App)>;

/// Eases from 0 to 1 as `on` turns true and back as it turns false. The first
/// render adopts the value without animating. Spatial callers keep the
/// default, which snaps under reduce motion.
pub fn ease(
    key: impl Into<ElementId>,
    on: bool,
    duration: Duration,
    window: &mut Window,
    cx: &mut App,
) -> f32 {
    transition(
        (key.into(), "ease"),
        if on { 1. } else { 0. },
        Transition::new(duration),
        window,
        cx,
    )
}

/// Like [`ease`] for opacity and color alone, which keep their timing under
/// reduce motion because nothing moves.
pub fn fade(
    key: impl Into<ElementId>,
    on: bool,
    duration: Duration,
    window: &mut Window,
    cx: &mut App,
) -> f32 {
    transition(
        (key.into(), "fade"),
        if on { 1. } else { 0. },
        Transition::new(duration).reduced_motion(ReducedMotion::Continue),
        window,
        cx,
    )
}

/// Enter and exit for something that mounts and unmounts. Unlike [`ease`],
/// it animates in on its first render. Returns how visible it is, 0 to 1, or
/// `None` once it has finished leaving and should not render.
pub fn presence(
    key: impl Into<ElementId>,
    present: bool,
    duration: Duration,
    window: &mut Window,
    cx: &mut App,
) -> Option<f32> {
    let sample = Presence::new(key.into(), present)
        .transition(Transition::new(duration))
        .sample(window, cx);
    sample.should_render().then_some(sample.progress)
}

/// How far, 0 to 1 eased, a motion that began at `start` has come. For rows
/// in a virtualized list, whose keyed state resets each time they scroll back
/// into view: the clock lives with the caller, so a row seen again after the
/// motion ended renders settled.
pub fn since(start: Instant, duration: Duration, window: &mut Window, cx: &App) -> f32 {
    let linear = progress(start, duration, window, cx);
    1. - (1. - linear).powi(3)
}

/// Like [`since`], but linear, for callers that shape their own curve, such
/// as a spring.
pub fn progress(start: Instant, duration: Duration, window: &mut Window, cx: &App) -> f32 {
    if cx.reduce_motion() {
        return 1.;
    }
    let linear = start.elapsed().as_secs_f32() / duration.as_secs_f32();
    if linear >= 1. {
        return 1.;
    }
    window.request_animation_frame();
    linear
}

/// An eased hover amount, for fading hover styles in and out instead of the
/// instant `.hover()` swap. Hover comes from the listener, which gpui-fast
/// holds through wheel scrolling, so the style also stays put while a list
/// scrolls under a resting pointer.
pub struct HoverFade {
    /// 0 at rest, 1 under the pointer.
    pub amount: f32,
    hovered: Entity<bool>,
}

impl HoverFade {
    pub fn new(key: impl Into<ElementId>, window: &mut Window, cx: &mut App) -> Self {
        let key = key.into();
        let hovered = window.use_keyed_state((key.clone(), "hovered"), cx, |_, _| false);
        let amount = fade(key, *hovered.read(cx), QUICK, window, cx);
        Self { amount, hovered }
    }

    /// `fill` at the current amount.
    pub fn fill(&self, fill: Hsla) -> Hsla {
        fill.opacity(self.amount)
    }

    /// Installs the hover listener that drives the fade on `el`. An element
    /// holds one hover listener, so `also` runs from it too.
    pub fn track(self, el: Stateful<Div>, also: Option<OnHover>) -> Stateful<Div> {
        let hovered = self.hovered;
        el.on_hover(move |entered, window, cx| {
            hovered.update(cx, |state, cx| {
                if *state != *entered {
                    *state = *entered;
                    cx.notify();
                }
            });
            if let Some(also) = &also {
                also(entered, window, cx);
            }
        })
    }
}

/// `to` laid over `from` at `amount` of its own opacity, so fading between
/// unrelated colors never passes through a third. Unlike `Hsla::blend`, which
/// keeps the bottom color's alpha, a tint over a clear fill still shows.
pub fn mix(from: Hsla, to: Hsla, amount: f32) -> Hsla {
    let (below, above) = (Rgba::from(from), Rgba::from(to.opacity(amount)));
    let a = above.a + below.a * (1. - above.a);
    if a <= 0. {
        return from;
    }
    let channel = |top: f32, bottom: f32| (top * above.a + bottom * below.a * (1. - above.a)) / a;
    Rgba {
        r: channel(above.r, below.r),
        g: channel(above.g, below.g),
        b: channel(above.b, below.b),
        a,
    }
    .into()
}

#[cfg(test)]
mod tests {
    use super::mix;
    use gpui_kit::{hsla, transparent_black};

    #[test]
    fn mixing_fully_reaches_a_translucent_target() {
        let tint = hsla(0., 1., 0.5, 0.16);
        let mixed = mix(transparent_black(), tint, 1.);
        assert!((mixed.a - 0.16).abs() < 1e-4);
    }

    #[test]
    fn mixing_nothing_keeps_the_base() {
        let base = hsla(0.6, 0.2, 0.3, 1.);
        let mixed = mix(base, hsla(0., 1., 0.5, 0.16), 0.);
        assert!((mixed.l - base.l).abs() < 1e-4 && (mixed.a - 1.).abs() < 1e-4);
    }
}
