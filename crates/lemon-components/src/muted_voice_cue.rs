use std::sync::LazyLock;
use std::time::Instant;

use gpui_kit::*;

use lemon_theme::tokens::{Radius, Tokens};

const SHAKE: f32 = 2.;
const SHAKE_HZ: f32 = 14.;

static CLOCK: LazyLock<Instant> = LazyLock::new(Instant::now);

pub fn muted_voice_cue(
    button: impl IntoElement,
    muted: bool,
    level: f32,
    window: &mut Window,
    cx: &App,
) -> Div {
    let t = Tokens::get(cx);
    let cue = div()
        .flex_none()
        .rounded(t.radius(Radius::Control))
        .child(button);
    if !muted || level <= 0. {
        return cue;
    }
    let cue = cue.shadow(vec![BoxShadow {
        color: t.danger.opacity(0.7 * level),
        offset: point(px(0.), px(0.)),
        blur_radius: px(4. + 8. * level),
        spread_radius: px(0.5 + 1.5 * level),
        inset: false,
    }]);
    if cx.reduce_motion() {
        return cue;
    }
    window.request_animation_frame();
    let phase = CLOCK.elapsed().as_secs_f32() * SHAKE_HZ * std::f32::consts::TAU;
    cue.relative().left(px(SHAKE * level * phase.sin()))
}
