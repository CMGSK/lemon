//! A room's level meter: bars that sway while someone talks and lie flat
//! when nobody does. Flat bars don't animate, so a quiet call asks for no
//! frames.

use std::f32::consts::TAU;
use std::time::Duration;

use gpui_kit::*;

use crate::design::tokens::Tokens;

const FLAT: f32 = 3.;

#[derive(IntoElement)]
pub struct Waveform {
    pub talking: bool,
    pub bars: usize,
    pub height: f32,
    /// Keeps element ids apart when two meters are on screen.
    pub id: &'static str,
}

impl RenderOnce for Waveform {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Tokens::get(cx);
        let Self {
            talking,
            bars,
            height,
            id,
        } = self;
        let color = if talking { t.online } else { t.ink_faint };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(2.5))
            .h(px(height))
            .children((0..bars).map(move |i| {
                let bar = div().w(px(2.5)).h(px(FLAT)).rounded_full().bg(color);
                if !talking {
                    return bar.into_any_element();
                }
                bar.with_animation(
                    (id, i),
                    Animation::new(Duration::from_millis(1400)).repeat(),
                    move |el, delta| el.h(px(level(i, bars, delta, height))),
                )
                .into_any_element()
            }))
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
