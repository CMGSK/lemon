use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::design::tokens::Tokens;

const TRACK: Pixels = px(3.);
/// Thicker under the pointer and while held, easier to aim at.
const TRACK_ACTIVE: Pixels = px(5.);
/// The knob at the fill's end, shown while the track is active.
const KNOB: Pixels = px(12.);

type ScrubHandler = Rc<dyn Fn(f32, &mut Window, &mut App)>;
type HoldHandler = Rc<dyn Fn(bool, &mut Window, &mut App)>;

/// A rounded rail, filled in the accent to a fraction, that follows a press and the drag after
/// it, wherever the pointer goes until the button lifts.
#[derive(IntoElement)]
pub struct ScrubTrack {
    id: ElementId,
    filled: f32,
    on_scrub: ScrubHandler,
    on_hold: HoldHandler,
}

impl ScrubTrack {
    /// `on_scrub` hears the fraction under the pointer, from 0 to 1;
    /// `on_hold` hears true on a press, and false once it lifts.
    pub fn new(
        id: impl Into<ElementId>,
        filled: f32,
        on_scrub: impl Fn(f32, &mut Window, &mut App) + 'static,
        on_hold: impl Fn(bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            filled: filled.clamp(0., 1.),
            on_scrub: Rc::new(on_scrub),
            on_hold: Rc::new(on_hold),
        }
    }
}

impl RenderOnce for ScrubTrack {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let held = window.use_keyed_state(
            ElementId::NamedChild(Arc::new(self.id.clone()), "held".into()),
            cx,
            |_, _| false,
        );
        let hovered = window.use_keyed_state(
            ElementId::NamedChild(Arc::new(self.id.clone()), "hovered".into()),
            cx,
            |_, _| false,
        );
        let holding = *held.read(cx);
        let active = holding || *hovered.read(cx);
        let accent = Tokens::get(cx).accent;
        let bounds = Rc::new(Cell::new(None::<Bounds<Pixels>>));
        let measured = bounds.clone();
        let grip = Grip {
            held,
            on_scrub: self.on_scrub,
            on_hold: self.on_hold,
        };
        let press = grip.clone();

        div()
            .id(self.id)
            .relative()
            .size_full()
            .flex()
            .items_center()
            .cursor_pointer()
            .on_hover(move |over, _, cx| {
                hovered.update(cx, |hovered, cx| {
                    *hovered = *over;
                    cx.notify();
                })
            })
            .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                if let Some(bounds) = bounds.get() {
                    press.hold(true, window, cx);
                    press.scrub(fraction(event.position, bounds), window, cx);
                }
            })
            .child(
                canvas(
                    move |bounds, _, _| measured.set(Some(bounds)),
                    move |bounds, _, window, _| {
                        if holding {
                            grip.follow(bounds, window);
                        }
                    },
                )
                .absolute()
                .inset_0(),
            )
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(if active { TRACK_ACTIVE } else { TRACK })
                    .rounded_full()
                    .bg(white().opacity(0.25))
                    .child(
                        div()
                            .h_full()
                            .w(relative(self.filled))
                            .rounded_full()
                            .bg(accent),
                    )
                    .when(active, |rail| {
                        rail.child(
                            div()
                                .absolute()
                                .top(relative(0.5))
                                .left(relative(self.filled))
                                .mt(-KNOB / 2.)
                                .ml(-KNOB / 2.)
                                .size(KNOB)
                                .rounded_full()
                                .bg(white())
                                .shadow_md(),
                        )
                    }),
            )
    }
}

/// A track's press, and who hears about it.
#[derive(Clone)]
struct Grip {
    held: Entity<bool>,
    on_scrub: ScrubHandler,
    on_hold: HoldHandler,
}

impl Grip {
    fn hold(&self, hold: bool, window: &mut Window, cx: &mut App) {
        self.held.update(cx, |held, cx| {
            *held = hold;
            cx.notify();
        });
        (self.on_hold)(hold, window, cx);
    }

    fn scrub(&self, fraction: f32, window: &mut Window, cx: &mut App) {
        (self.on_scrub)(fraction, window, cx);
    }

    /// Follows the pointer across the whole window while the press lasts.
    fn follow(self, bounds: Bounds<Pixels>, window: &mut Window) {
        let lift = self.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase != DispatchPhase::Capture {
                return;
            }
            match event.pressed_button {
                Some(MouseButton::Left) => self.scrub(fraction(event.position, bounds), window, cx),
                // The lift happened outside the window.
                _ => self.hold(false, window, cx),
            }
        });
        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
            if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                lift.hold(false, window, cx);
            }
        });
    }
}

fn fraction(position: Point<Pixels>, bounds: Bounds<Pixels>) -> f32 {
    ((position.x - bounds.origin.x) / bounds.size.width).clamp(0., 1.)
}
