use std::f32::consts::TAU;

use gpui_kit::{Window, fill, point, px, size};

use super::palette::Palette;
use super::scene::Scene;
use super::{CELL, Grid};
use crate::auth::login::dither;

const MOTES: usize = 20;

pub(super) fn draw(
    scene: &Scene,
    grid: &Grid,
    palette: &Palette,
    elapsed: f32,
    window: &mut Window,
) {
    if grid.columns <= 4 || grid.rows <= 4 {
        return;
    }
    let (origin, extent, center) = (grid.origin, grid.extent, scene.lemon.center());
    let lean = (
        ((scene.light.0 - center.0) / extent.0.max(1.)).clamp(-0.85, 0.85),
        ((scene.light.1 - center.1) / extent.1.max(1.)).clamp(-0.85, 0.85),
    );
    for index in 0..MOTES {
        let near = index % 3 == 0;
        let (rise, parallax) = if near { (14., 28.) } else { (7., 10.) };
        let seed = (
            dither::grain(index * 13 + 7, 3),
            dither::grain(5, index * 19 + 11),
        );
        let drift = (elapsed * 0.45 + seed.1 * TAU).sin() * 14.;
        let x = ((0.28 + seed.0 * 0.70) * extent.0 + drift - lean.0 * parallax)
            .rem_euclid(extent.0)
            + origin.0;
        let y = (seed.1 * extent.1 - elapsed * rise - lean.1 * parallax).rem_euclid(extent.1)
            + origin.1;
        if !scene.in_air((x, y)) {
            continue;
        }
        let column = ((x - origin.0) / CELL) as usize;
        let row = ((y - origin.1) / CELL) as usize;
        if column >= grid.columns || row >= grid.rows {
            continue;
        }
        let (color, side, inset) = if near {
            (palette.near_mote, px(3.), 1.)
        } else {
            (palette.far_mote, px(2.), 2.)
        };
        let corner = point(
            px(origin.0 + column as f32 * CELL + inset),
            px(origin.1 + row as f32 * CELL + inset),
        );
        window.paint_quad(fill(gpui_kit::Bounds::new(corner, size(side, side)), color));
    }
}
