//! The sign-in backdrop: a big lemon in dithered cells, lit by a light the
//! caller places, over a clean darkroom canvas with a warm golden aura,
//! spring-driven pointer wake, and click shockwaves. Veiled, it also covers
//! what lies beneath and falls away cell by cell.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::LazyLock;
use std::time::Instant;

use gpui_kit::*;

use super::dither;
use super::light::{Light, PointerState, RIPPLE_LIFE};
use super::shading::{Lemon, Point, Spot};
use crate::design::tokens::Tokens;

/// The side of one cell, in pixels.
const CELL: f32 = 6.;
const CELL_PX: usize = 6;
/// The peel's 8-step citrus ramp, deep umber shadow to bright cream glint.
const PEEL: [u32; 8] = [
    0x140e00, 0x3b2600, 0x734b00, 0xb57c00, 0xe8b400, 0xffd836, 0xfff07a, 0xffffe6,
];
/// The citrus leaf's 5-step botanical green ramp.
const LEAF: [u32; 5] = [0x0b1d10, 0x183d20, 0x2d6b34, 0x52a648, 0x9ce878];
/// The woody stem's 3-step olive-bark ramp.
const STEM: [u32; 3] = [0x24190c, 0x543c20, 0x8c693d];
/// How much the peel's grain jitters its brightness.
const GRAIN: f32 = 0.065;
/// How far the halo around the light reaches, squared, in pixels.
const HALO_REACH: f32 = 7_200.;
/// How fast the splash's light circles the lemon, in radians per second.
const ORBIT_SPEED: f32 = 0.9;
/// How much of a veil's fall order comes from the dither instead of the
/// distance from the lemon, so its edge breaks up instead of drawing a
/// clean circle.
const SCATTER: f32 = 0.3;
/// How wide the lit rim along the veil's falling edge is, in fall order.
pub(super) const RIM: f32 = 0.06;

static EPOCH: LazyLock<Instant> = LazyLock::new(Instant::now);

/// Reusable BGRA staging buffer + single GPU dynamic texture for the dithered
/// lemon, collapsing tens of thousands of per-cell quads into one draw call
/// with sparse dirty-cell clearing and partial-band GPU uploads.
#[derive(Default)]
struct StageSurface {
    pixels: Vec<u8>,
    standing: Vec<bool>,
    /// Packed `(row << 16) | col` coordinates painted on the previous frame
    /// so we only zero touched cells instead of clearing the full 8 MiB buffer.
    prev_cells: Vec<u32>,
    curr_cells: Vec<u32>,
    last_had_veil: bool,
    texture: Option<(DynamicTexture, (u32, u32), AnyWindowHandle)>,
}

impl Global for StageSurface {}

/// Where the stage's light comes from.
#[derive(Clone)]
pub(super) enum Lamp {
    /// Live spring-simulated pointer light, stepped directly during paint so
    /// the enclosing login view never re-renders on mouse movement.
    Pointer(Rc<RefCell<Light>>),
    /// Circling the lemon on its own, for the splash.
    Orbit,
    /// Straight in front, so the whole peel lights up at once.
    Front,
}

/// The lemon lit by `lamp`, over the window's own background.
pub(super) fn stage(lamp: Lamp, cx: &App) -> impl IntoElement {
    cells(lamp, None, cx)
}

/// The lemon lit head-on over an opaque cover, with every cell whose turn
/// in the fall order is below `fallen` already gone. Cells fall from the
/// lemon's middle outward, and the ones about to go light up.
pub(super) fn veil(fallen: f32, cx: &App) -> impl IntoElement {
    cells(Lamp::Front, Some(fallen), cx)
}

fn hsla_to_bgra(color: Hsla) -> [u8; 4] {
    let rgba: Rgba = color.into();
    let to_u8 = |c: f32| (c.clamp(0., 1.) * 255.).round() as u8;
    [to_u8(rgba.b), to_u8(rgba.g), to_u8(rgba.r), to_u8(rgba.a)]
}

#[inline]
fn blend_over(dst: [u8; 4], src: [u8; 4]) -> [u8; 4] {
    let a = src[3] as u32;
    if a == 255 || dst[3] == 0 {
        return src;
    }
    if a == 0 {
        return dst;
    }
    let inv = 255 - a;
    let out_a = a + (dst[3] as u32 * inv + 127) / 255;
    if out_a == 0 {
        return [0, 0, 0, 0];
    }
    let ch = |s: u8, d: u8| -> u8 {
        let num = s as u32 * a + (d as u32 * dst[3] as u32 * inv + 127) / 255;
        ((num + out_a / 2) / out_a).min(255) as u8
    };
    [
        ch(src[0], dst[0]),
        ch(src[1], dst[1]),
        ch(src[2], dst[2]),
        out_a.min(255) as u8,
    ]
}

#[inline]
fn fill_square(
    pixels: &mut [u8],
    stride_px: usize,
    (x, y): (usize, usize),
    side: usize,
    bgra: [u8; 4],
    over_cover: bool,
) {
    if over_cover && bgra[3] < 255 {
        for dy in 0..side {
            let start = ((y + dy) * stride_px + x) * 4;
            for px in pixels[start..start + side * 4].as_chunks_mut::<4>().0 {
                *px = blend_over(*px, bgra);
            }
        }
    } else {
        for dy in 0..side {
            let start = ((y + dy) * stride_px + x) * 4;
            pixels[start..start + side * 4]
                .as_chunks_mut::<4>()
                .0
                .fill(bgra);
        }
    }
}

#[inline]
fn clear_cell(pixels: &mut [u8], stride_px: usize, col: usize, row: usize) {
    let x = col * CELL_PX;
    let y = row * CELL_PX;
    for dy in 0..CELL_PX {
        let start = ((y + dy) * stride_px + x) * 4;
        pixels[start..start + CELL_PX * 4].fill(0);
    }
}

fn cells(lamp: Lamp, fallen: Option<f32>, cx: &App) -> impl IntoElement {
    let t = Tokens::get(cx);
    let peel = PEEL.map(|tone| hsla_to_bgra(Hsla::from(rgb(tone))));
    let leaf = LEAF.map(|tone| hsla_to_bgra(Hsla::from(rgb(tone))));
    let stem = STEM.map(|tone| hsla_to_bgra(Hsla::from(rgb(tone))));
    let rim = peel[PEEL.len() - 1];
    let cover = hsla_to_bgra(Hsla { a: 1., ..t.window });
    let floor = hsla_to_bgra(hsla(0., 0., 0., if t.is_dark() { 0.62 } else { 0.16 }));
    let halo_core_hsla = t.accent.opacity(0.76);
    let halo_outer_hsla = t.accent.opacity(0.36);
    let halo_core = hsla_to_bgra(halo_core_hsla);
    let halo_outer = hsla_to_bgra(halo_outer_hsla);
    let ripple_hi = peel[PEEL.len() - 2];
    let aura = hsla_to_bgra(t.accent.opacity(if t.is_dark() { 0.22 } else { 0.14 }));
    let dust_lit_hsla = t.accent.opacity(if t.is_dark() { 0.26 } else { 0.18 });
    let dust_lit = hsla_to_bgra(dust_lit_hsla);
    canvas(
        |_, _, _| (),
        move |bounds, _, window, cx| {
            let origin = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
            let extent = (f32::from(bounds.size.width), f32::from(bounds.size.height));
            if extent.0 <= 0. || extent.1 <= 0. {
                return;
            }
            let reduced = cx.reduce_motion();
            let elapsed = match &lamp {
                Lamp::Front => 0.,
                Lamp::Pointer(_) | Lamp::Orbit => {
                    if reduced {
                        0.
                    } else {
                        window.request_animation_frame();
                        EPOCH.elapsed().as_secs_f32()
                    }
                }
            };
            let pstate = match &lamp {
                Lamp::Pointer(light_cell) => {
                    let mut light = light_cell.borrow_mut();
                    if !reduced {
                        light.step(Instant::now());
                    }
                    light.snapshot()
                }
                Lamp::Orbit | Lamp::Front => PointerState::default(),
            };
            let lemon = Lemon::framed_interactive(
                origin,
                extent,
                pstate.at,
                pstate.vel,
                pstate.wobble,
                elapsed,
            );
            let light = match &lamp {
                Lamp::Pointer(_) => pstate.at.unwrap_or_else(|| lemon.resting_light()),
                Lamp::Front => lemon.center(),
                Lamp::Orbit => lemon.orbit(elapsed * ORBIT_SPEED),
            };
            let speed = pstate.vel.0.hypot(pstate.vel.1);
            let speed_boost = (speed / 1200.).clamp(0., 0.45);
            let halo_reach = HALO_REACH * (1. + speed_boost * 0.9);
            let max_halo_near = halo_reach * 4.4;
            let halo_rad = max_halo_near.sqrt();
            let has_trail = pstate.trail.iter().any(|k| k.energy > 0.02);
            let has_ripples = pstate.ripples.iter().any(|r| r.active);
            let toward = lemon.light_from(light);
            let half = Lemon::half_vector(toward);
            let center = lemon.center();
            let half_len = lemon.half_length();
            let p_norm_x = ((light.0 - center.0) / extent.0.max(1.)).clamp(-0.85, 0.85);
            let p_norm_y = ((light.1 - center.1) / extent.1.max(1.)).clamp(-0.85, 0.85);
            let beam_dx = center.0 - light.0;
            let beam_dy = center.1 - light.1;
            let beam_len = beam_dx.hypot(beam_dy).max(1.);
            let beam_dir = (beam_dx / beam_len, beam_dy / beam_len);
            let aura_center = (
                center.0 + toward[0] * half_len * 0.22,
                center.1 + toward[1] * half_len * 0.22,
            );
            let aura_reach = (half_len * 1.15) * (half_len * 1.15);
            let max_aura_near = aura_reach * 3.8;
            let aura_rad = max_aura_near.sqrt();
            let reach = farthest(center, origin, extent);
            let columns = (extent.0 / CELL).ceil() as usize;
            let rows = (extent.1 / CELL).ceil() as usize;
            let tex_w = columns * CELL_PX;
            let tex_h = rows * CELL_PX;
            let tex_size = (tex_w as u32, tex_h as u32);
            let current_window = window.window_handle();
            let has_veil = fallen.is_some();

            let surface = cx.default_global::<StageSurface>();
            let same_texture = surface
                .texture
                .is_some_and(|(_, sz, win)| sz == tex_size && win == current_window);
            let full_clear = !same_texture || has_veil || surface.last_had_veil;
            let mut dirty_r0 = rows;
            let mut dirty_r1 = 0usize;

            if full_clear {
                surface.pixels.resize(tex_w * tex_h * 4, 0);
                surface.pixels.fill(0);
                surface.prev_cells.clear();
                dirty_r0 = 0;
                dirty_r1 = rows;
            } else {
                for &packed in &surface.prev_cells {
                    let r = (packed >> 16) as usize;
                    let c = (packed & 0xffff) as usize;
                    if r < rows && c < columns {
                        clear_cell(&mut surface.pixels, tex_w, c, r);
                        dirty_r0 = dirty_r0.min(r);
                        dirty_r1 = dirty_r1.max(r + 1);
                    }
                }
            }
            surface.curr_cells.clear();
            surface.last_had_veil = has_veil;

            // Compute tight active cell bounding box for the non-veil fast path,
            // skipping ~70% of completely empty darkroom cells in O(1).
            let (row_start, row_end, col_start, col_end) = if has_veil {
                (0, rows, 0, columns)
            } else {
                let (mut min_x, mut min_y, mut max_x, mut max_y) = lemon.bounds(toward);
                // Expand by aura.
                min_x = min_x.min(aura_center.0 - aura_rad);
                min_y = min_y.min(aura_center.1 - aura_rad);
                max_x = max_x.max(aura_center.0 + aura_rad);
                max_y = max_y.max(aura_center.1 + aura_rad);
                // Expand by pointer halo + spotlight cone.
                let cone_pad = (22. + half_len * 0.55).max(halo_rad);
                min_x = min_x.min(light.0 - cone_pad);
                min_y = min_y.min(light.1 - cone_pad);
                max_x = max_x.max(light.0 + cone_pad);
                max_y = max_y.max(light.1 + cone_pad);
                // Expand by active comet wake knots.
                if has_trail {
                    for knot in &pstate.trail {
                        if knot.energy > 0.02 {
                            min_x = min_x.min(knot.at.0 - 78.);
                            min_y = min_y.min(knot.at.1 - 78.);
                            max_x = max_x.max(knot.at.0 + 78.);
                            max_y = max_y.max(knot.at.1 + 78.);
                        }
                    }
                }
                // Expand by active click ripples.
                if has_ripples {
                    for r in &pstate.ripples {
                        if r.active {
                            let rad = r.age * 640. + 32.;
                            min_x = min_x.min(r.origin.0 - rad);
                            min_y = min_y.min(r.origin.1 - rad);
                            max_x = max_x.max(r.origin.0 + rad);
                            max_y = max_y.max(r.origin.1 + rad);
                        }
                    }
                }
                let c0 = (((min_x - origin.0) / CELL).floor().max(0.) as usize).min(columns);
                let c1 = (((max_x - origin.0) / CELL).ceil().max(0.) as usize).min(columns);
                let r0 = (((min_y - origin.1) / CELL).floor().max(0.) as usize).min(rows);
                let r1 = (((max_y - origin.1) / CELL).ceil().max(0.) as usize).min(rows);
                (r0, r1, c0, c1)
            };

            let pixels = &mut surface.pixels;
            let standing = &mut surface.standing;
            let curr_cells = &mut surface.curr_cells;
            if has_veil {
                standing.resize(columns, true);
                standing.fill(true);
            }

            for row in row_start..row_end {
                let y = origin.1 + row as f32 * CELL;
                let py = row * CELL_PX;
                if let Some(fallen) = fallen {
                    for (column, stands_slot) in standing.iter_mut().enumerate() {
                        let x = origin.0 + column as f32 * CELL;
                        let middle = (x + CELL / 2., y + CELL / 2.);
                        let distance = (middle.0 - center.0).hypot(middle.1 - center.1) / reach;
                        let turn = distance
                            .mul_add(1. - SCATTER, dither::threshold(column, row) * SCATTER);
                        let stands = turn >= fallen + RIM;
                        *stands_slot = stands;
                        let px_x = column * CELL_PX;
                        if stands {
                            fill_square(pixels, tex_w, (px_x, py), CELL_PX, cover, false);
                        } else if turn >= fallen {
                            fill_square(pixels, tex_w, (px_x, py), CELL_PX - 1, rim, false);
                        }
                    }
                }
                let mid_y = y + CELL / 2.;
                let dy = mid_y - light.1;
                let dy2 = dy * dy;
                let ady = mid_y - aura_center.1;
                let ady2 = ady * ady;
                let row_in_aura = ady2 < max_aura_near;
                let row_in_halo = dy2 < max_halo_near;
                let mut row_painted = false;

                #[allow(clippy::needless_range_loop)]
                for column in col_start..col_end {
                    if has_veil && !standing[column] {
                        continue;
                    }
                    let x = origin.0 + column as f32 * CELL;
                    let middle = (x + CELL / 2., mid_y);
                    let cutoff = dither::threshold(column, row);
                    let (color, inset) = match lemon.spot(middle, toward, half) {
                        Spot::Peel(brightness) => {
                            let grain = (dither::grain(column, row) - 0.5) * GRAIN;
                            let tone = dither::tone(brightness + grain, column, row, peel.len());
                            (peel[tone], 0usize)
                        }
                        Spot::Leaf(brightness) => {
                            let grain = (dither::grain(column, row) - 0.5) * (GRAIN * 0.6);
                            let tone = dither::tone(brightness + grain, column, row, leaf.len());
                            (leaf[tone], 0usize)
                        }
                        Spot::Stem(brightness) => {
                            let tone = dither::tone(brightness, column, row, stem.len());
                            (stem[tone], 0usize)
                        }
                        Spot::Floor(depth) if depth > cutoff => (floor, usize::from(depth < 0.45)),
                        Spot::Floor(_) | Spot::Air => {
                            // 1. Expanding golden shockwave ripples on click.
                            let mut ripple_hit = None;
                            if has_ripples {
                                for r in &pstate.ripples {
                                    if !r.active {
                                        continue;
                                    }
                                    let radius = r.age * 640.;
                                    let rdy = (mid_y - r.origin.1).abs();
                                    if rdy > radius + 30. {
                                        continue;
                                    }
                                    let dist = (middle.0 - r.origin.0).hypot(rdy);
                                    let band = (dist - radius).abs();
                                    if band < 30. {
                                        let fade = 1. - r.age / RIPPLE_LIFE;
                                        let strength = (1. - band / 30.) * fade * fade * 0.85;
                                        if strength > cutoff {
                                            ripple_hit = Some(if strength > 0.34 {
                                                (ripple_hi, 0usize)
                                            } else {
                                                (halo_outer, 1usize)
                                            });
                                            break;
                                        }
                                    }
                                }
                            }
                            if let Some(hit) = ripple_hit {
                                hit
                            } else {
                                // 2. Velocity-reactive lamp halo + decaying comet wake.
                                let dx = middle.0 - light.0;
                                let mut glow = if row_in_halo {
                                    let near = dx.mul_add(dx, dy2);
                                    if near < max_halo_near {
                                        (-near / halo_reach).exp() * (0.56 + speed_boost * 0.35)
                                    } else {
                                        0.
                                    }
                                } else {
                                    0.
                                };
                                if has_trail && glow <= 0.24 {
                                    for knot in &pstate.trail {
                                        if knot.energy <= 0.02 {
                                            continue;
                                        }
                                        let kdy = mid_y - knot.at.1;
                                        let kdy2 = kdy * kdy;
                                        if kdy2 >= 5_800. {
                                            continue;
                                        }
                                        let kdx = middle.0 - knot.at.0;
                                        let kdist2 = kdx.mul_add(kdx, kdy2);
                                        if kdist2 < 5_800. {
                                            let kg = (-kdist2 / 1_450.).exp() * knot.energy * 0.48;
                                            if kg > glow {
                                                glow = kg;
                                            }
                                        }
                                    }
                                }
                                if glow > cutoff {
                                    if glow > 0.24 {
                                        (halo_core, 1usize)
                                    } else {
                                        (halo_outer, 1usize)
                                    }
                                } else if row_in_aura && {
                                    let adx = middle.0 - aura_center.0;
                                    let anear = adx.mul_add(adx, ady2);
                                    anear < max_aura_near
                                        && (-anear / aura_reach).exp() * 0.28 > cutoff
                                } {
                                    (aura, 1usize)
                                } else {
                                    let along = dx * beam_dir.0 + dy * beam_dir.1;
                                    let in_beam = if along > 0. && along < beam_len {
                                        let perp = (dx * beam_dir.1 - dy * beam_dir.0).abs();
                                        let cone_w = 22. + (along / beam_len) * half_len * 0.55;
                                        perp < cone_w && (1. - perp / cone_w) * 0.14 > cutoff
                                    } else {
                                        false
                                    };
                                    if in_beam {
                                        (dust_lit, 1usize)
                                    } else {
                                        continue;
                                    }
                                }
                            }
                        }
                    };
                    let side = (CELL_PX - 1).saturating_sub(inset * 2).max(1);
                    fill_square(
                        pixels,
                        tex_w,
                        (column * CELL_PX + inset, py + inset),
                        side,
                        color,
                        has_veil,
                    );
                    if !has_veil {
                        curr_cells.push(((row as u32) << 16) | (column as u32));
                        row_painted = true;
                    }
                }
                if row_painted {
                    dirty_r0 = dirty_r0.min(row);
                    dirty_r1 = dirty_r1.max(row + 1);
                }
            }

            std::mem::swap(&mut surface.prev_cells, &mut surface.curr_cells);

            let full_stride = (tex_w * 4) as u32;
            let draw_bounds = Bounds::new(bounds.origin, size(px(tex_w as f32), px(tex_h as f32)));

            let existing = surface.texture.and_then(|(tex, sz, win)| {
                if sz == tex_size && win == current_window {
                    Some(tex)
                } else {
                    None
                }
            });
            let texture = if let Some(tex) = existing {
                if dirty_r0 < dirty_r1 {
                    let y0 = dirty_r0 * CELL_PX;
                    let y1 = (dirty_r1 * CELL_PX).min(tex_h);
                    let dirty_bounds = Bounds::new(
                        point(DevicePixels(0), DevicePixels(y0 as i32)),
                        size(DevicePixels(tex_w as i32), DevicePixels((y1 - y0) as i32)),
                    );
                    let start = y0 * full_stride as usize;
                    let end = y1 * full_stride as usize;
                    let _ = window.update_dynamic_texture(
                        tex,
                        dirty_bounds,
                        &surface.pixels[start..end],
                        full_stride,
                    );
                }
                Some(tex)
            } else {
                if let Some((old_tex, _, old_win)) = surface.texture.take()
                    && old_win == current_window
                {
                    window.remove_dynamic_texture(old_tex);
                }
                let full_size = size(DevicePixels(tex_w as i32), DevicePixels(tex_h as i32));
                match window.create_dynamic_texture(full_size, &surface.pixels, full_stride) {
                    Ok(tex) => {
                        surface.texture = Some((tex, tex_size, current_window));
                        Some(tex)
                    }
                    Err(_) => None,
                }
            };

            if let Some(tex) = texture {
                let _ = window.paint_dynamic_texture(draw_bounds, tex);
            }

            // Sparse multi-depth parallax citrus pollen sparks painted directly as
            // 20 tiny GPU quads so they never expand the dynamic texture's dirty rect.
            if !has_veil && columns > 4 && rows > 4 {
                const MOTES: usize = 20;
                for i in 0..MOTES {
                    let near_layer = i % 3 == 0;
                    let seed_x = dither::grain(i * 13 + 7, 3);
                    let seed_y = dither::grain(5, i * 19 + 11);
                    let speed_y = if near_layer { 14. } else { 7. };
                    let parallax_scale = if near_layer { 28. } else { 10. };
                    let drift_x = (elapsed * 0.45 + seed_y * std::f32::consts::TAU).sin() * 14.;
                    let mx = ((0.28 + seed_x * 0.70) * extent.0 + drift_x
                        - p_norm_x * parallax_scale)
                        .rem_euclid(extent.0)
                        + origin.0;
                    let my = (seed_y * extent.1 - elapsed * speed_y - p_norm_y * parallax_scale)
                        .rem_euclid(extent.1)
                        + origin.1;
                    if !matches!(lemon.spot((mx, my), toward, half), Spot::Air) {
                        continue;
                    }
                    let col = ((mx - origin.0) / CELL) as usize;
                    let row = ((my - origin.1) / CELL) as usize;
                    if col < columns && row < rows {
                        let (mote_color, mote_side, inset) = if near_layer {
                            (halo_outer_hsla, 3.0f32, 1.0f32)
                        } else {
                            (dust_lit_hsla, 2.0f32, 2.0f32)
                        };
                        let qx = origin.0 + col as f32 * CELL + inset;
                        let qy = origin.1 + row as f32 * CELL + inset;
                        window.paint_quad(fill(
                            Bounds::new(point(px(qx), px(qy)), size(px(mote_side), px(mote_side))),
                            mote_color,
                        ));
                    }
                }
            }
        },
    )
    .absolute()
    .inset_0()
    .size_full()
}

/// How far the stage's farthest corner is from `center`.
fn farthest(center: Point, origin: Point, extent: Point) -> f32 {
    let dx = (center.0 - origin.0).max(origin.0 + extent.0 - center.0);
    let dy = (center.1 - origin.1).max(origin.1 + extent.1 - center.1);
    dx.hypot(dy).max(1.)
}

#[cfg(test)]
mod bench {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::Arc;
    use std::time::Instant;

    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{
        AppContext as _, Context, HeadlessAppContext, IntoElement, Render, Window, assets, init,
        platform, px, size,
    };

    use super::{Lamp, Light, stage};

    struct StageBenchView {
        light: Rc<RefCell<Light>>,
        tick: usize,
    }

    impl Render for StageBenchView {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let x = 300. + (self.tick as f32) * 15.;
            let y = 240. + (self.tick as f32) * 5.;
            self.light.borrow_mut().aim((x, y), true);
            stage(Lamp::Pointer(self.light.clone()), cx)
        }
    }

    #[test]
    #[ignore]
    fn login_stage_benchmark() {
        let mut cx = HeadlessAppContext::with_platform(
            platform::current_platform(true).text_system(),
            Arc::new(assets::AllAssets),
            platform::current_headless_renderer,
        );
        cx.update(|cx| {
            init(cx);
            crate::settings::AppSettings::default().install(cx);
        });
        let mut view_slot = None;
        let handle: gpui_kit::AnyWindowHandle = cx
            .open_window(size(px(1920.), px(1080.)), |window, cx| {
                let view = cx.new(|_| StageBenchView {
                    light: Rc::new(RefCell::new(Light::default())),
                    tick: 0,
                });
                view_slot = Some(view.clone());
                cx.new(|cx| gpui_kit::base::Root::new(view, window, cx))
            })
            .expect("open headless window")
            .into();
        let view = view_slot.unwrap();

        for i in 0..5 {
            view.update(&mut cx, |v, cx| {
                v.tick = i;
                cx.notify();
            });
            cx.update_window(handle, |_, window, cx| window.render_frame(cx))
                .expect("warmup");
        }

        let frames = 60usize;
        let t0 = Instant::now();
        for i in 0..frames {
            view.update(&mut cx, |v, cx| {
                v.tick = i + 10;
                cx.notify();
            });
            cx.update_window(handle, |_, window, cx| window.render_frame(cx))
                .expect("frame");
        }
        let elapsed_ms = t0.elapsed().as_secs_f64() * 1e3;
        let per_frame_ms = elapsed_ms / frames as f64;
        println!(
            "BENCH {{\"frames\":{frames},\"total_ms\":{:.3},\"per_frame_ms\":{:.3}}}",
            elapsed_ms, per_frame_ms
        );
    }
}
