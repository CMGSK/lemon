//! A mute button that glows red and shakes as you talk while muted, so you
//! notice nobody hears you. Under reduce motion it only glows.

use std::sync::LazyLock;
use std::time::Instant;

use gpui_kit::*;

use crate::design::tokens::Tokens;

/// Widest swing, in pixels, at full level.
const SHAKE: f32 = 2.;
/// Swings per second.
const SHAKE_HZ: f32 = 14.;

static CLOCK: LazyLock<Instant> = LazyLock::new(Instant::now);

/// `button` as it looks while you talk at `level`, 0 to 1. Unmuted or quiet,
/// it is left exactly as it was.
pub fn muted_voice_cue(
    button: Stateful<Div>,
    muted: bool,
    level: f32,
    window: &mut Window,
    cx: &App,
) -> Stateful<Div> {
    if !muted || level <= 0. {
        return button;
    }
    let danger = Tokens::get(cx).danger;
    let button = button.shadow(vec![BoxShadow {
        color: danger.opacity(0.7 * level),
        offset: point(px(0.), px(0.)),
        blur_radius: px(4. + 8. * level),
        spread_radius: px(0.5 + 1.5 * level),
        inset: false,
    }]);
    if cx.reduce_motion() {
        return button;
    }
    window.request_animation_frame();
    let phase = CLOCK.elapsed().as_secs_f32() * SHAKE_HZ * std::f32::consts::TAU;
    button.relative().left(px(SHAKE * level * phase.sin()))
}
