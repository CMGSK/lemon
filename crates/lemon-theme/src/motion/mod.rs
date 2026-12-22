use std::time::{Duration, Instant};

use gpui_kit::base::animation::cubic_bezier;
use gpui_kit::base::motion::{Presence, ReducedMotion, Transition, transition};
use gpui_kit::*;

mod glide;
mod linger;
mod ramp;
mod zoom;

pub use glide::Glide;
pub use linger::{Lingering, linger};
pub use ramp::Ramp;
pub use zoom::{Pose, Shape, Zoom};

pub const QUICK: Duration = Duration::from_millis(120);
pub const STANDARD: Duration = Duration::from_millis(180);
pub const EXPRESSIVE: Duration = Duration::from_millis(240);
pub const SLIDE: Duration = Duration::from_millis(280);

pub type OnHover = Box<dyn Fn(&bool, &mut Window, &mut App)>;

pub fn leaving(duration: Duration) -> Duration {
    duration * 2 / 3
}

pub fn ease_out(t: f32) -> f32 {
    1. - (1. - t).powi(3)
}

pub fn ease_in_out(t: f32) -> f32 {
    cubic_bezier(0.42, 0., 0.58, 1.)(t)
}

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

pub fn presence(
    key: impl Into<ElementId>,
    present: bool,
    duration: Duration,
    window: &mut Window,
    cx: &mut App,
) -> Option<f32> {
    let duration = if present { duration } else { leaving(duration) };
    let sample = Presence::new(key.into(), present)
        .transition(Transition::new(duration))
        .sample(window, cx);
    sample.should_render().then_some(sample.progress)
}

pub fn since(start: Instant, duration: Duration, window: &mut Window, cx: &App) -> f32 {
    ease_out(progress(start, duration, window, cx))
}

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

pub struct HoverFade {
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

    pub fn fill(&self, fill: Hsla) -> Hsla {
        fill.opacity(self.amount)
    }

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
