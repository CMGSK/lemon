use std::sync::LazyLock;
use std::time::Instant;

use gpui_kit::*;

use lemon_theme::tokens::Tokens;

const SHAKE: f32 = 2.;
const SHAKE_HZ: f32 = 14.;

static CLOCK: LazyLock<Instant> = LazyLock::new(Instant::now);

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
