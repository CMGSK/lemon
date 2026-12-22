use super::palette::Palette;
use super::pixels::Strip;
use super::{CELL, CELL_PX, Grid};
use crate::auth::login::dither;
use crate::auth::login::shading::Point;

const SCATTER: f32 = 0.3;
pub(in crate::auth::login) const RIM: f32 = 0.06;

pub(super) struct Veil {
    center: Point,
    reach: f32,
    fallen: f32,
}

impl Veil {
    pub fn new(center: Point, grid: &Grid, fallen: f32) -> Self {
        let (origin, extent) = (grid.origin, grid.extent);
        let dx = (center.0 - origin.0).max(origin.0 + extent.0 - center.0);
        let dy = (center.1 - origin.1).max(origin.1 + extent.1 - center.1);
        Self {
            center,
            reach: dx.hypot(dy).max(1.),
            fallen,
        }
    }

    pub fn draw_row(
        &self,
        (row, top): (usize, usize),
        grid: &Grid,
        palette: &Palette,
        strip: &mut Strip,
        standing: &mut [bool],
    ) {
        let dy = grid.origin.1 + row as f32 * CELL + CELL / 2. - self.center.1;
        for (column, standing) in standing.iter_mut().enumerate() {
            let dx = grid.middle(column) - self.center.0;
            let turn = (dx.hypot(dy) / self.reach)
                .mul_add(1. - SCATTER, dither::threshold(column, row) * SCATTER);
            *standing = turn >= self.fallen + RIM;
            let at = (column * CELL_PX, top);
            if *standing {
                strip.fill(at, CELL_PX, palette.cover);
            } else if turn >= self.fallen {
                strip.fill(at, CELL_PX - 1, palette.rim);
            }
        }
    }
}
