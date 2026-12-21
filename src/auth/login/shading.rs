//! The sign-in lemon as a lit 3D shape: given a point and where the light
//! is, how bright the peel, leaf, or stem is there, or how deep the shadow
//! on the floor. Plain numbers in window pixels; the stage turns them into
//! dithered cells.

use std::sync::LazyLock;

/// Light sits this far in front of the screen, in half-lengths, so the
/// peel facing the viewer is never wholly dark.
const LIGHT_DEPTH: f32 = 1.05;
/// The tilt at rest, in radians: tip up to the right.
const REST_ANGLE: f32 = -0.3;
/// How far the lemon may lean toward the light either way.
const MAX_LEAN: f32 = 0.25;
/// Girth over length.
const GIRTH: f32 = 0.78;
/// Leaf orientation in lemon-local space: arching up and back over the
/// upper-right shoulder of the fruit.
const LEAF_ANGLE: f32 = -2.28;
const LEAF_LENGTH: f32 = 0.66;
const LEAF_WIDTH: f32 = 0.24;

pub(super) type Point = (f32, f32);

/// Precomputed `(1 - t^2)^0.6` table for `t in 0..=1`, avoiding `powf` per cell.
static PROFILE_LUT: LazyLock<[f32; 257]> = LazyLock::new(|| {
    let mut lut = [0.0f32; 257];
    for (i, slot) in lut.iter_mut().enumerate() {
        let t = i as f32 / 256.;
        *slot = (1. - t * t).max(0.).powf(0.6);
    }
    lut
});

/// Precomputed `sin(2π * i / 256)` table for fast object-space peel dimples.
static SIN_LUT: LazyLock<[f32; 256]> = LazyLock::new(|| {
    let mut lut = [0.0f32; 256];
    for (i, slot) in lut.iter_mut().enumerate() {
        *slot = (i as f32 * (std::f32::consts::TAU / 256.)).sin();
    }
    lut
});

#[inline]
fn fast_sin(x: f32) -> f32 {
    let idx = (x * (256. / std::f32::consts::TAU)) as i32 as usize & 255;
    SIN_LUT[idx]
}

#[inline]
fn fast_cos(x: f32) -> f32 {
    let idx = ((x * (256. / std::f32::consts::TAU)) as i32 as usize).wrapping_add(64) & 255;
    SIN_LUT[idx]
}

/// Where the lemon sits and how it's turned.
pub(super) struct Lemon {
    center: Point,
    half_length: f32,
    half_girth: f32,
    inv_half_length: f32,
    inv_half_girth: f32,
    #[cfg(test)]
    angle: f32,
    sin_a: f32,
    cos_a: f32,
    leaf_sin: f32,
    leaf_cos: f32,
    /// Vertical bob in pixels (negative = floating higher).
    bob: f32,
    /// Parallax offset in pixels (lemon drifts subtly toward the pointer).
    parallax: Point,
    /// 3D yaw & pitch normal tilt toward the pointer.
    yaw: f32,
    pitch: f32,
    /// Axis-aligned bounding box of the fruit (peel + leaf + stem) in pixels.
    fruit_bounds: (f32, f32, f32, f32),
}

/// What a point of the stage shows.
#[derive(Debug, PartialEq)]
pub(super) enum Spot {
    /// Peel, at a brightness in 0..=1.
    Peel(f32),
    /// Citrus leaf, at a brightness in 0..=1.
    Leaf(f32),
    /// Woody stem, at a brightness in 0..=1.
    Stem(f32),
    /// The lemon's shadow on the floor, at a depth in 0..=1.
    Floor(f32),
    Air,
}

impl Lemon {
    /// The lemon for a stage at `origin` of `size`: right of center, where
    /// the form on the left leaves room, and turned a little toward `light`.
    pub(super) fn framed(origin: Point, size: Point, light: Option<Point>) -> Self {
        Self::framed_interactive(origin, size, light, (0., 0.), 0., 0.)
    }

    /// Like [`framed`], with gentle organic breathing, 3D parallax toward the
    /// pointer, velocity-driven leaf flutter, and poke wobble.
    pub(super) fn framed_interactive(
        origin: Point,
        size: Point,
        light: Option<Point>,
        vel: Point,
        wobble: f32,
        time: f32,
    ) -> Self {
        let (width, height) = size;
        let half_length = (width * 0.2).min(height * 0.34);
        let half_girth = half_length * GIRTH;
        let bob = if time == 0. {
            0.
        } else {
            (time * 1.15).sin() * (half_girth * 0.032)
        };
        let sway = if time == 0. {
            0.
        } else {
            (time * 0.72).cos() * 0.024
        };
        let base_center = (origin.0 + width * 0.66, origin.1 + height * 0.5 + bob);
        let (norm_x, norm_y) = light.map_or((0., 0.), |(x, y)| {
            (
                ((x - base_center.0) / width.max(1.)).clamp(-0.85, 0.85),
                ((y - base_center.1) / height.max(1.)).clamp(-0.85, 0.85),
            )
        });
        let parallax = (norm_x * 20., norm_y * 14.);
        let center = (base_center.0 + parallax.0, base_center.1 + parallax.1);
        let lean = (norm_x * 0.6).clamp(-MAX_LEAN, MAX_LEAN);
        let angle = REST_ANGLE + lean + sway + wobble * 0.14;
        let (sin_a, cos_a) = angle.sin_cos();
        // Fast horizontal sweeps gently flutter the citrus leaf.
        let leaf_flutter = (vel.0 * 0.00022).clamp(-0.18, 0.18) + wobble * 0.22;
        let (leaf_sin, leaf_cos) = (LEAF_ANGLE + leaf_flutter).sin_cos();
        // Subtle tactile squash-stretch during a poke wobble.
        let squash = 1. + wobble * 0.045;
        let half_length = half_length * squash;
        let half_girth = half_girth / squash;
        // Conservative world-space AABB enclosing peel + leaf + stem.
        let reach_r = half_length * 1.48;
        let fruit_bounds = (
            center.0 - reach_r,
            center.1 - reach_r,
            center.0 + reach_r,
            center.1 + reach_r,
        );
        Self {
            center,
            half_length,
            half_girth,
            inv_half_length: 1. / half_length.max(1.),
            inv_half_girth: 1. / half_girth.max(1.),
            #[cfg(test)]
            angle,
            sin_a,
            cos_a,
            leaf_sin,
            leaf_cos,
            bob,
            parallax,
            yaw: norm_x * 0.24,
            pitch: norm_y * 0.20,
            fruit_bounds,
        }
    }

    pub(super) fn center(&self) -> Point {
        self.center
    }

    pub(super) fn half_length(&self) -> f32 {
        self.half_length
    }

    /// Conservative `(min_x, min_y, max_x, max_y)` enclosing peel, leaf, stem,
    /// and floor shadow for the given `light` direction.
    pub(super) fn bounds(&self, light: [f32; 3]) -> (f32, f32, f32, f32) {
        let (sx0, sy0, sx1, sy1) = self.shadow_bounds(light);
        (
            self.fruit_bounds.0.min(sx0),
            self.fruit_bounds.1.min(sy0),
            self.fruit_bounds.2.max(sx1),
            self.fruit_bounds.3.max(sy1),
        )
    }

    fn shadow_params(&self, light: [f32; 3]) -> (f32, f32, f32, f32, f32) {
        let height_factor = 1. - (self.bob / (self.half_girth * 0.35)).clamp(-0.14, 0.14);
        let cx = self.center.0 - self.parallax.0 * 1.35 - light[0] * self.half_length * 0.55;
        let cy = self.center.1 - self.parallax.1 * 1.25 - self.bob + self.half_girth * 1.20
            - light[1] * self.half_girth * 0.25;
        let rx = self.half_length * 1.12 * height_factor;
        let ry = self.half_girth * 0.23 * height_factor;
        (cx, cy, rx, ry, height_factor)
    }

    fn shadow_bounds(&self, light: [f32; 3]) -> (f32, f32, f32, f32) {
        let (cx, cy, rx, ry, _) = self.shadow_params(light);
        // exp(-r^2) > 0.18 only when r^2 < 1.72 (r < 1.32).
        (
            cx - rx * 1.35,
            cy - ry * 1.35,
            cx + rx * 1.35,
            cy + ry * 1.35,
        )
    }

    /// Where the light sits before the pointer has moved: up and to the
    /// left, the way a studio shot is lit.
    pub(super) fn resting_light(&self) -> Point {
        (
            self.center.0 - self.half_length * 0.85,
            self.center.1 - self.half_girth * 1.55,
        )
    }

    /// A light circling the lemon, `turn` radians around, riding a little
    /// high so the top of the peel catches it.
    pub(super) fn orbit(&self, turn: f32) -> Point {
        let (sin, cos) = turn.sin_cos();
        (
            self.center.0 + cos * self.half_length * 1.35,
            self.center.1 + sin * self.half_girth * 1.6 - self.half_girth * 0.55,
        )
    }

    /// The unit direction from the lemon toward a light at `light`.
    pub(super) fn light_from(&self, light: Point) -> [f32; 3] {
        normalize([
            light.0 - self.center.0,
            light.1 - self.center.1,
            self.half_length * LIGHT_DEPTH,
        ])
    }

    /// Half-vector between `light` and the viewer `[0, 0, 1]`, precomputed
    /// once per frame.
    pub(super) fn half_vector(light: [f32; 3]) -> [f32; 3] {
        normalize([light[0], light[1], light[2] + 1.])
    }

    #[inline]
    pub(super) fn spot(&self, (x, y): Point, light: [f32; 3], half: [f32; 3]) -> Spot {
        if x >= self.fruit_bounds.0
            && x <= self.fruit_bounds.2
            && y >= self.fruit_bounds.1
            && y <= self.fruit_bounds.3
        {
            let (dx, dy) = (x - self.center.0, y - self.center.1);
            let (sin, cos) = (self.sin_a, self.cos_a);
            let u = (dx * cos + dy * sin) * self.inv_half_length;
            let v = (-dx * sin + dy * cos) * self.inv_half_girth;

            // 1. Check the curled citrus leaf sitting slightly in front of the
            //    upper-right shoulder so it overlaps cleanly.
            if u > 0.35
                && u < 1.38
                && v > -0.95
                && v < 0.25
                && let Some(brightness) = self.leaf_spot(u, v, light, half)
            {
                return Spot::Leaf(brightness);
            }

            // 2. Main lemon peel with dimpled normal map + 3-point studio lighting.
            let reach = profile(u.abs());
            if reach > 0. && v.abs() <= reach {
                let across = v / reach;
                let depth = (1. - across * across).max(0.).sqrt() * reach;

                // Tactile citrus peel micro-dimples in object space (LUT trig).
                let p1 = fast_sin(u * 24. + v * 10.) * fast_cos(v * 22. - u * 8.);
                let p2 = fast_cos(u * 39. - v * 17.) * fast_sin(v * 35. + u * 14.);
                let dimple = p1 * 0.62 + p2 * 0.38;

                let [nu, nv, nz] = normalize([
                    u * 0.9 + dimple * 0.055 - self.yaw,
                    v + dimple * 0.055 - self.pitch,
                    depth * 1.12,
                ]);
                let normal = [nu * cos - nv * sin, nu * sin + nv * cos, nz];

                let ndl = dot(normal, light);
                let diffuse = ndl.max(0.);
                let wrap = ((ndl + 0.28) / 1.28).max(0.);
                let ndh = dot(normal, half).max(0.);
                let ndh2 = ndh * ndh;
                let ndh4 = ndh2 * ndh2;
                let ndh8 = ndh4 * ndh4;
                let sheen = ndh8 * ndh8; // powi(16)
                let ndh32 = sheen * sheen;
                let ndh64 = ndh32 * ndh32;
                let shine = ndh64 * sheen * ndh8; // powi(88)

                let fresnel_base = 1. - normal[2].clamp(0., 1.);
                let fresnel = fresnel_base * fresnel_base * fresnel_base;
                let rim = fresnel * (0.24 + 0.36 * wrap);
                let bounce = normal[1].max(0.) * 0.10;
                let stem_ao = if u > 0.92 {
                    1. - ((u - 0.92) * (1. / 0.22)).clamp(0., 1.) * 0.16
                } else {
                    1.
                };

                let brightness = (0.05
                    + diffuse * 0.54
                    + wrap * 0.14
                    + sheen * 0.16
                    + shine * 0.52
                    + rim
                    + bounce
                    + dimple * 0.018)
                    * stem_ao;
                return Spot::Peel(brightness.clamp(0., 1.));
            }

            // 3. Woody stem sprouting from the top-right tip.
            if u > 0.98
                && u < 1.32
                && v > -0.30
                && v < 0.12
                && let Some(brightness) = self.stem_spot(u, v, light, half)
            {
                return Spot::Stem(brightness);
            }
        }

        // 4. Cast shadow on the floor below — fast AABB rejection skips exp() on ~96% of cells.
        let (cx, cy, rx, ry, height_factor) = self.shadow_params(light);
        let sx = (x - cx) / rx;
        if sx.abs() > 1.35 {
            return Spot::Air;
        }
        let sy = (y - cy) / ry;
        let r2 = sx.mul_add(sx, sy * sy);
        if r2 > 1.82 {
            return Spot::Air;
        }
        let depth = (-r2).exp() / height_factor;
        if depth > 0.18 {
            Spot::Floor((depth * 0.92).min(1.))
        } else {
            Spot::Air
        }
    }

    fn leaf_spot(&self, u: f32, v: f32, light: [f32; 3], half: [f32; 3]) -> Option<f32> {
        // Leaf anchored near the stem base at (1.10, -0.09).
        let du = u - 1.10;
        let dv = v + 0.09;
        let along = du * self.leaf_cos + dv * self.leaf_sin;
        if !(0. ..=LEAF_LENGTH).contains(&along) {
            return None;
        }
        let t = along / LEAF_LENGTH;
        let across_raw = -du * self.leaf_sin + dv * self.leaf_cos;
        // Gentle organic arch along the leaf blade.
        let across = across_raw - 0.09 * t * (1. - t);
        let half_w = LEAF_WIDTH * (t * (1. - t)).powf(0.55) * (1. + 0.45 * (1. - t));
        if half_w <= 0.005 || across.abs() > half_w {
            return None;
        }
        let side = across / half_w;
        // Folded V-profile along the central midrib + gentle lengthwise arch.
        let midrib = (1. - (side.abs() * 7.).min(1.)) * 0.22;
        let ln_u = (0.45 - t) * 0.55;
        let ln_v = side * 0.48 + side.signum() * 0.16;
        let ln_z = (1. - side * side * 0.35).sqrt();
        // Rotate leaf normal back into lemon space, then world space.
        let lu = ln_u * self.leaf_cos - ln_v * self.leaf_sin;
        let lv = ln_u * self.leaf_sin + ln_v * self.leaf_cos;
        let [nu, nv, nz] = normalize([lu, lv, ln_z]);
        let normal = [
            nu * self.cos_a - nv * self.sin_a,
            nu * self.sin_a + nv * self.cos_a,
            nz,
        ];
        let ndl = dot(normal, light);
        let diffuse = ((ndl + 0.25) / 1.25).max(0.);
        let shine = dot(normal, half).max(0.).powi(28);
        let fresnel = (1. - normal[2].clamp(0., 1.)).powi(2);
        let brightness = 0.12 + diffuse * 0.58 + shine * 0.32 + midrib * 0.16 + fresnel * 0.14;
        Some(brightness.clamp(0., 1.))
    }

    fn stem_spot(&self, u: f32, v: f32, light: [f32; 3], half: [f32; 3]) -> Option<f32> {
        // Curved twig from (1.03, 0.0) out to (1.24, -0.18).
        let t = (u - 1.03) / 0.21;
        if !(0. ..=1.).contains(&t) {
            return None;
        }
        let center_v = -0.18 * t * t;
        let dist = v - center_v;
        let radius = 0.042 * (1. - 0.25 * t);
        if dist.abs() > radius {
            return None;
        }
        let across = dist / radius;
        let nz = (1. - across * across).max(0.).sqrt();
        let normal = normalize([-across * self.sin_a, across * self.cos_a, nz]);
        let diffuse = dot(normal, light).max(0.);
        let shine = dot(normal, half).max(0.).powi(18);
        Some((0.14 + diffuse * 0.65 + shine * 0.22).clamp(0., 1.))
    }
}

/// The lemon's half-girth at `along` half-lengths from its middle, with a
/// nub at each tip.
#[inline]
fn profile(along: f32) -> f32 {
    let body = if along <= 1. {
        let scaled = along * 256.;
        let idx = (scaled as usize).min(255);
        let frac = scaled - idx as f32;
        let a = PROFILE_LUT[idx];
        let b = PROFILE_LUT[idx + 1];
        a + (b - a) * frac
    } else {
        0.
    };
    let nub = if (0.9..1.13).contains(&along) {
        0.2 * (1.13 - along) * (1. / 0.23)
    } else {
        0.
    };
    body.max(nub)
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0].mul_add(b[0], a[1].mul_add(b[1], a[2] * b[2]))
}

fn normalize(v: [f32; 3]) -> [f32; 3] {
    let length = dot(v, v).sqrt().max(f32::EPSILON);
    v.map(|c| c / length)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lemon() -> Lemon {
        Lemon::framed((0., 0.), (1000., 600.), None)
    }

    fn spot(lemon: &Lemon, point: Point, light: [f32; 3]) -> Spot {
        lemon.spot(point, light, Lemon::half_vector(light))
    }

    fn brightness(spot: Spot) -> f32 {
        match spot {
            Spot::Peel(b) => b,
            other => panic!("expected peel, got {other:?}"),
        }
    }

    #[test]
    fn the_lemon_sits_right_of_center_with_air_around_it() {
        let lemon = lemon();
        let light = lemon.light_from(lemon.resting_light());
        assert!(matches!(spot(&lemon, (660., 300.), light), Spot::Peel(_)));
        assert_eq!(spot(&lemon, (20., 20.), light), Spot::Air);
        assert_eq!(spot(&lemon, (300., 300.), light), Spot::Air);
    }

    #[test]
    fn the_side_facing_the_light_is_brighter() {
        let lemon = lemon();
        let from_left = lemon.light_from((0., 300.));
        let left = brightness(spot(&lemon, (600., 300.), from_left));
        let right = brightness(spot(&lemon, (720., 300.), from_left));
        assert!(left > right, "left {left} should outshine right {right}");
    }

    #[test]
    fn the_shadow_lies_on_the_floor_below() {
        let lemon = lemon();
        let overhead = lemon.light_from((660., -1000.));
        let below = 300. + lemon.half_girth * 1.4;
        assert!(matches!(
            spot(&lemon, (660., below), overhead),
            Spot::Floor(_)
        ));
    }

    #[test]
    fn it_leans_toward_the_light_but_only_so_far() {
        let rest = Lemon::framed((0., 0.), (1000., 600.), Some((660., 0.))).angle;
        let right = Lemon::framed((0., 0.), (1000., 600.), Some((900., 0.))).angle;
        let far_left = Lemon::framed((0., 0.), (1000., 600.), Some((-5000., 0.))).angle;
        assert_eq!(rest, REST_ANGLE);
        assert!(right > rest);
        assert_eq!(far_left, REST_ANGLE - MAX_LEAN);
    }

    #[test]
    fn citrus_leaf_and_stem_appear_near_the_upper_right_tip() {
        let lemon = lemon();
        let light = lemon.light_from(lemon.resting_light());
        let mut saw_leaf = false;
        let mut saw_stem = false;
        for y in (120..360).step_by(4) {
            for x in (680..940).step_by(4) {
                match spot(&lemon, (x as f32, y as f32), light) {
                    Spot::Leaf(_) => saw_leaf = true,
                    Spot::Stem(_) => saw_stem = true,
                    _ => {}
                }
            }
        }
        assert!(saw_leaf, "expected citrus leaf cells near upper-right tip");
        assert!(saw_stem, "expected woody stem cells near upper-right tip");
    }
}
