//! A room's level meter: bars that sway while someone talks and lie flat
//! when nobody does. Flat bars don't animate, so a quiet call asks for no
//! frames. Rendered in its own leaf view with a single animation and canvas so
//! speaking animates only the meter, never the enclosing voice panel.

use std::f32::consts::TAU;
use std::time::Duration;

use gpui_kit::*;

use crate::design::tokens::Tokens;

const FLAT: f32 = 3.;
const BAR: f32 = 2.5;
const GAP: f32 = 2.5;

pub struct Waveform {
    talking: bool,
    bars: usize,
    height: f32,
    /// Keeps element ids apart when two meters are on screen.
    id: &'static str,
}

impl Waveform {
    pub fn new(bars: usize, height: f32, id: &'static str) -> Self {
        Self {
            talking: false,
            bars,
            height,
            id,
        }
    }

    pub fn set_talking(&mut self, talking: bool, cx: &mut Context<Self>) {
        if self.talking != talking {
            self.talking = talking;
            cx.notify();
        }
    }
}

impl Render for Waveform {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Tokens::get(cx);
        let (talking, bars, height, id) = (self.talking, self.bars, self.height, self.id);
        let color = if talking { t.online } else { t.ink_faint };
        let width = bars as f32 * BAR + bars.saturating_sub(1) as f32 * GAP;
        let box_el = div().flex_none().w(px(width)).h(px(height));
        if !talking {
            return box_el
                .child(
                    canvas(
                        |_, _, _| {},
                        move |bounds, _, window, _| {
                            paint_bars(bounds, bars, height, None, color, window)
                        },
                    )
                    .size_full(),
                )
                .into_any_element();
        }
        box_el
            .with_animation(
                id,
                Animation::new(Duration::from_millis(1400)).repeat(),
                move |el, delta| {
                    el.child(
                        canvas(
                            |_, _, _| {},
                            move |bounds, _, window, _| {
                                paint_bars(bounds, bars, height, Some(delta), color, window)
                            },
                        )
                        .size_full(),
                    )
                },
            )
            .into_any_element()
    }
}

fn paint_bars(
    bounds: Bounds<Pixels>,
    bars: usize,
    height: f32,
    delta: Option<f32>,
    color: Hsla,
    window: &mut Window,
) {
    let radius = px(BAR / 2.);
    let mid_y = bounds.origin.y + bounds.size.height / 2.;
    for i in 0..bars {
        let h = match delta {
            Some(delta) => level(i, bars, delta, height),
            None => FLAT,
        };
        let x = bounds.origin.x + px(i as f32 * (BAR + GAP));
        let y = mid_y - px(h / 2.);
        window.paint_quad(
            fill(Bounds::new(point(x, y), size(px(BAR), px(h))), color).corner_radii(radius),
        );
    }
}

/// One bar's height at a point in the loop: a few out-of-phase waves under an
/// envelope, so it reads like speech rather than a sine.
fn level(i: usize, bars: usize, delta: f32, height: f32) -> f32 {
    let x = i as f32;
    let phase = delta * TAU;
    let level = 0.5 + 0.30 * (x * 0.9 + phase).sin() + 0.20 * (x * 2.3 - phase * 2.).sin();
    let half = bars as f32 / 2.;
    let envelope = 1. - ((x - half) / (half * 1.25)).powi(2);
    FLAT + (height - FLAT) * (level * envelope).clamp(0., 1.)
}
