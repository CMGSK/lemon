use std::time::{Duration, Instant};

use gpui_kit::*;

/// Generic event for closing an overlayed window
pub(super) struct OverlayCloseRequested;

/// Lightweight one-shot cubic ease-out entrance clock for floating overlays.
/// Requests animation frames only while settling and costs zero frames at rest.
pub(super) struct Entrance {
    started: Instant,
    duration: Duration,
    done: bool,
}

impl Entrance {
    pub(super) fn new(duration: Duration) -> Self {
        Self {
            started: Instant::now(),
            duration,
            done: false,
        }
    }

    /// Returns eased progress in `0.0..=1.0`, advancing until settled.
    /// Snaps straight to `1.0` when reduced motion is enabled.
    pub(super) fn progress(&mut self, window: &mut Window, cx: &App) -> f32 {
        if self.done || cx.reduce_motion() {
            self.done = true;
            return 1.;
        }
        let t = (self.started.elapsed().as_secs_f32() / self.duration.as_secs_f32()).clamp(0., 1.);
        if t >= 1. {
            self.done = true;
            1.
        } else {
            window.request_animation_frame();
            let inv = 1. - t;
            1. - inv * inv * inv
        }
    }
}

pub(super) fn dismiss_listener<E: ?Sized, T: EventEmitter<OverlayCloseRequested>>(
    cx: &Context<T>,
) -> impl Fn(&E, &mut Window, &mut App) + 'static {
    cx.listener(|_, _, _, cx| cx.emit(OverlayCloseRequested))
}

pub(super) fn close_on_escape<T: EventEmitter<OverlayCloseRequested>>(
    cx: &Context<T>,
) -> impl Fn(&KeyDownEvent, &mut Window, &mut App) + 'static {
    cx.listener(|_, event: &KeyDownEvent, _, cx| {
        if event.keystroke.key == "escape" {
            cx.stop_propagation();
            cx.emit(OverlayCloseRequested);
        }
    })
}

pub(super) fn backdrop<T: EventEmitter<OverlayCloseRequested>>(
    id: &'static str,
    cx: &Context<T>,
) -> Stateful<Div> {
    div()
        .id(id)
        .absolute()
        .inset_0()
        .bg(rgba(0x000000cc))
        .occlude()
        .on_click(dismiss_listener(cx))
}

pub(super) fn render<T: EventEmitter<OverlayCloseRequested>>(
    frame: Stateful<Div>,
    backdrop: Stateful<Div>,
    content: impl IntoElement,
    cx: &Context<T>,
) -> impl IntoElement {
    deferred(
        frame
            .on_key_down(close_on_escape(cx))
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .child(backdrop)
            .child(content),
    )
    .with_priority(1)
}
