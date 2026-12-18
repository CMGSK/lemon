//! The joke theme, poured in from the composer (see `chat::lemon_phrase`): acid yellow, a
//! clashing hot pink, and cartoon outlines with hard drop shadows where the
//! other themes have soft glass.

use gpui_kit::{BoxShadow, Hsla, hsla, point, px};

use super::tokens::{Look, Tokens, hex};

/// The pulp brown every outline, shadow and letter is drawn in.
const PULP: u32 = 0x3b2a00;

pub(super) fn tokens(look: Look) -> Tokens {
    let ink = hex(PULP, 1.);
    let accent = hex(0xff2e93, 1.);
    Tokens {
        look,
        window: hex(0xfff44f, 1.),
        sheet: hex(0xfffbb0, 1.),
        raised: hex(0xffd1ec, 1.),
        well: hex(0xe5d400, 0.35),
        capsule: hex(0xb6ff3b, 1.),
        ink,
        ink_muted: ink.opacity(0.72),
        ink_faint: ink.opacity(0.5),
        hover: hex(0xff2e93, 0.14),
        hairline: ink.opacity(0.35),
        rim_light: hex(0xffffff, 0.9),
        accent,
        accent_text: hex(0xd4006a, 1.),
        accent_ink: hex(0xffffff, 1.),
        accent_wash: accent.opacity(0.18),
        online: hex(0x39b200, 1.),
        idle: hex(0x8b5cf6, 1.),
        danger: hex(0xff5f00, 1.),
        link: hex(0x0038ff, 1.),
    }
}

/// A cut-out sticker: a pulp outline and a hard shadow `depth` pixels down
/// and to the right, with no blur at all.
pub(super) fn sticker(depth: f32) -> Vec<BoxShadow> {
    let pulp = hex(PULP, 1.);
    vec![
        BoxShadow {
            color: pulp,
            offset: point(px(0.), px(0.)),
            blur_radius: px(0.),
            spread_radius: px(1.5),
            inset: true,
        },
        BoxShadow {
            color: pulp.opacity(0.9),
            offset: point(px(depth), px(depth)),
            blur_radius: px(0.),
            spread_radius: px(0.),
            inset: false,
        },
    ]
}

/// Identity tints at full blast.
pub(super) fn tint(hue: f32) -> (Hsla, Hsla) {
    let h = hue / 360.;
    (hsla(h, 1., 0.68, 1.), hsla(h, 1., 0.18, 1.))
}
