use gpui_kit::*;

use super::pixels::{Bgra, bgra};
use lemon_theme::tokens::Tokens;

const PEEL: [u32; 8] = [
    0x140e00, 0x3b2600, 0x734b00, 0xb57c00, 0xe8b400, 0xffd836, 0xfff07a, 0xffffe6,
];
const LEAF: [u32; 5] = [0x0b1d10, 0x183d20, 0x2d6b34, 0x52a648, 0x9ce878];
const STEM: [u32; 3] = [0x24190c, 0x543c20, 0x8c693d];

pub(super) struct Palette {
    pub peel: [Bgra; PEEL.len()],
    pub leaf: [Bgra; LEAF.len()],
    pub stem: [Bgra; STEM.len()],
    pub rim: Bgra,
    pub ripple: Bgra,
    pub cover: Bgra,
    pub floor: Bgra,
    pub halo_core: Bgra,
    pub halo_outer: Bgra,
    pub aura: Bgra,
    pub dust: Bgra,
    pub near_mote: Hsla,
    pub far_mote: Hsla,
}

impl Palette {
    pub fn new(cx: &App) -> Self {
        let t = Tokens::get(cx);
        let by_mode = |dark, light| if t.is_dark() { dark } else { light };
        let tone = |tone| bgra(rgb(tone).into());
        let peel = PEEL.map(tone);
        let halo_outer = t.accent.opacity(0.36);
        let dust = t.accent.opacity(by_mode(0.26, 0.18));
        Self {
            peel,
            leaf: LEAF.map(tone),
            stem: STEM.map(tone),
            rim: peel[PEEL.len() - 1],
            ripple: peel[PEEL.len() - 2],
            cover: bgra(Hsla { a: 1., ..t.window }),
            floor: bgra(hsla(0., 0., 0., by_mode(0.62, 0.16))),
            halo_core: bgra(t.accent.opacity(0.76)),
            halo_outer: bgra(halo_outer),
            aura: bgra(t.accent.opacity(by_mode(0.22, 0.14))),
            dust: bgra(dust),
            near_mote: halo_outer,
            far_mote: dust,
        }
    }
}
