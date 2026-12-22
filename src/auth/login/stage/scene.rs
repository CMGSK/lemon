use std::ops::Range;

use super::CELL;
use super::palette::Palette;
use super::pixels::Bgra;
use crate::auth::login::dither;
use crate::auth::login::light::{PointerState, RIPPLE_LIFE, Ripple, TrailKnot};
use crate::auth::login::shading::{Lemon, Point, Spot};

const GRAIN: f32 = 0.065;
const HALO_REACH: f32 = 7_200.;
const HALO_BRIGHT: f32 = 0.24;
const TRAIL_REACH: f32 = 1_450.;
const TRAIL_FAR: f32 = 5_800.;
const TRAIL_PAD: f32 = 78.;
const RIPPLE_SPEED: f32 = 640.;
const RIPPLE_WIDTH: f32 = 30.;
const BEAM_WIDTH: f32 = 22.;
const BEAM_SPREAD: f32 = 0.55;

pub(super) struct Cell {
    pub color: Bgra,
    pub inset: usize,
}

pub(super) struct Region {
    pub rows: Range<usize>,
    pub columns: Range<usize>,
}

pub(super) struct RowLight {
    mid_y: f32,
    from_light: f32,
    from_aura: f32,
}

pub(super) struct Scene {
    pub lemon: Lemon,
    pub light: Point,
    toward: [f32; 3],
    half: [f32; 3],
    halo: Halo,
    aura: Aura,
    beam: Beam,
    trail: Vec<TrailKnot>,
    ripples: Vec<Ripple>,
}

struct Halo {
    reach: f32,
    far: f32,
    strength: f32,
}

struct Aura {
    center: Point,
    reach: f32,
    far: f32,
}

struct Beam {
    direction: Point,
    length: f32,
    spread: f32,
}

impl Scene {
    pub fn new(lemon: Lemon, light: Point, pointer: &PointerState) -> Self {
        let toward = lemon.light_from(light);
        let (center, half_length) = (lemon.center(), lemon.half_length());
        let boost = (pointer.vel.0.hypot(pointer.vel.1) / 1200.).clamp(0., 0.45);
        let halo_reach = HALO_REACH * (1. + boost * 0.9);
        let aura_reach = (half_length * 1.15) * (half_length * 1.15);
        let (dx, dy) = (center.0 - light.0, center.1 - light.1);
        let length = dx.hypot(dy).max(1.);
        let trail: Vec<_> = pointer
            .trail
            .into_iter()
            .filter(|k| k.energy > 0.02)
            .collect();
        let ripples: Vec<_> = pointer.ripples.into_iter().filter(|r| r.active).collect();
        Self {
            half: Lemon::half_vector(toward),
            halo: Halo {
                reach: halo_reach,
                far: halo_reach * 4.4,
                strength: 0.56 + boost * 0.35,
            },
            aura: Aura {
                center: (
                    center.0 + toward[0] * half_length * 0.22,
                    center.1 + toward[1] * half_length * 0.22,
                ),
                reach: aura_reach,
                far: aura_reach * 3.8,
            },
            beam: Beam {
                direction: (dx / length, dy / length),
                length,
                spread: half_length * BEAM_SPREAD,
            },
            trail,
            ripples,
            lemon,
            light,
            toward,
        }
    }

    pub fn region(&self, origin: Point, columns: usize, rows: usize) -> Region {
        let mut lit = self.lemon.bounds(self.toward);
        let mut include = |at: Point, pad: f32| {
            lit.0 = lit.0.min(at.0 - pad);
            lit.1 = lit.1.min(at.1 - pad);
            lit.2 = lit.2.max(at.0 + pad);
            lit.3 = lit.3.max(at.1 + pad);
        };
        include(self.aura.center, self.aura.far.sqrt());
        include(
            self.light,
            (BEAM_WIDTH + self.beam.spread).max(self.halo.far.sqrt()),
        );
        for knot in &self.trail {
            include(knot.at, TRAIL_PAD);
        }
        for ripple in &self.ripples {
            include(ripple.origin, ripple.age * RIPPLE_SPEED + 32.);
        }
        let first = |at: f32, most: usize| ((at / CELL).floor().max(0.) as usize).min(most);
        let last = |at: f32, most: usize| ((at / CELL).ceil().max(0.) as usize).min(most);
        Region {
            rows: first(lit.1 - origin.1, rows)..last(lit.3 - origin.1, rows),
            columns: first(lit.0 - origin.0, columns)..last(lit.2 - origin.0, columns),
        }
    }

    pub fn row(&self, mid_y: f32) -> RowLight {
        RowLight {
            mid_y,
            from_light: mid_y - self.light.1,
            from_aura: mid_y - self.aura.center.1,
        }
    }

    pub fn in_air(&self, at: Point) -> bool {
        matches!(self.lemon.spot(at, self.toward, self.half), Spot::Air)
    }

    #[inline]
    pub fn cell(
        &self,
        palette: &Palette,
        light: &RowLight,
        x: f32,
        (column, row): (usize, usize),
    ) -> Option<Cell> {
        let grain = |amount: f32| (dither::grain(column, row) - 0.5) * amount;
        let solid = |color| Some(Cell { color, inset: 0 });
        let cutoff = dither::threshold(column, row);
        match self.lemon.spot((x, light.mid_y), self.toward, self.half) {
            Spot::Peel(brightness) => {
                let tones = palette.peel;
                solid(tones[dither::tone(brightness + grain(GRAIN), column, row, tones.len())])
            }
            Spot::Leaf(brightness) => {
                let tones = palette.leaf;
                let brightness = brightness + grain(GRAIN * 0.6);
                solid(tones[dither::tone(brightness, column, row, tones.len())])
            }
            Spot::Stem(brightness) => {
                let tones = palette.stem;
                solid(tones[dither::tone(brightness, column, row, tones.len())])
            }
            Spot::Floor(depth) if depth > cutoff => Some(Cell {
                color: palette.floor,
                inset: usize::from(depth < 0.45),
            }),
            Spot::Floor(_) | Spot::Air => self.air(palette, light, x, cutoff),
        }
    }

    #[inline]
    fn air(&self, palette: &Palette, light: &RowLight, x: f32, cutoff: f32) -> Option<Cell> {
        if let Some(strength) = self.ripple(light, x, cutoff) {
            return Some(if strength > 0.34 {
                Cell {
                    color: palette.ripple,
                    inset: 0,
                }
            } else {
                Cell {
                    color: palette.halo_outer,
                    inset: 1,
                }
            });
        }
        let glow = self.glow(light, x);
        let color = if glow > cutoff {
            if glow > HALO_BRIGHT {
                palette.halo_core
            } else {
                palette.halo_outer
            }
        } else if self.aura.glow(light, x) > cutoff {
            palette.aura
        } else if self.beam.glow(light, x - self.light.0) > cutoff {
            palette.dust
        } else {
            return None;
        };
        Some(Cell { color, inset: 1 })
    }

    #[inline]
    fn ripple(&self, light: &RowLight, x: f32, cutoff: f32) -> Option<f32> {
        self.ripples.iter().find_map(|ripple| {
            let radius = ripple.age * RIPPLE_SPEED;
            let dy = (light.mid_y - ripple.origin.1).abs();
            if dy > radius + RIPPLE_WIDTH {
                return None;
            }
            let band = ((x - ripple.origin.0).hypot(dy) - radius).abs();
            if band >= RIPPLE_WIDTH {
                return None;
            }
            let fade = 1. - ripple.age / RIPPLE_LIFE;
            let strength = (1. - band / RIPPLE_WIDTH) * fade * fade * 0.85;
            (strength > cutoff).then_some(strength)
        })
    }

    #[inline]
    fn glow(&self, light: &RowLight, x: f32) -> f32 {
        let halo = self.halo.glow(light, x - self.light.0);
        if halo > HALO_BRIGHT {
            return halo;
        }
        self.trail.iter().fold(halo, |glow, knot| {
            let dy = light.mid_y - knot.at.1;
            if dy * dy >= TRAIL_FAR {
                return glow;
            }
            let dx = x - knot.at.0;
            let near = dx.mul_add(dx, dy * dy);
            if near >= TRAIL_FAR {
                return glow;
            }
            glow.max((-near / TRAIL_REACH).exp() * knot.energy * 0.48)
        })
    }
}

impl Halo {
    #[inline]
    fn glow(&self, light: &RowLight, dx: f32) -> f32 {
        falloff(dx, light.from_light, self.reach, self.far) * self.strength
    }
}

impl Aura {
    #[inline]
    fn glow(&self, light: &RowLight, x: f32) -> f32 {
        falloff(x - self.center.0, light.from_aura, self.reach, self.far) * 0.28
    }
}

impl Beam {
    #[inline]
    fn glow(&self, light: &RowLight, dx: f32) -> f32 {
        let dy = light.from_light;
        let along = dx * self.direction.0 + dy * self.direction.1;
        if along <= 0. || along >= self.length {
            return 0.;
        }
        let across = (dx * self.direction.1 - dy * self.direction.0).abs();
        let width = BEAM_WIDTH + (along / self.length) * self.spread;
        (1. - across / width) * 0.14
    }
}

#[inline]
fn falloff(dx: f32, dy: f32, reach: f32, far: f32) -> f32 {
    let dy2 = dy * dy;
    if dy2 >= far {
        return 0.;
    }
    let near = dx.mul_add(dx, dy2);
    if near < far {
        (-near / reach).exp()
    } else {
        0.
    }
}
