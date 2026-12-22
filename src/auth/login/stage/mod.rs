#[cfg(test)]
mod bench;
mod motes;
mod palette;
mod pixels;
mod scene;
mod surface;
mod veil;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::LazyLock;
use std::time::Instant;

use gpui_kit::*;

use self::palette::Palette;
use self::pixels::Strip;
use self::scene::{Region, Scene};
use self::surface::Surface;
pub use self::surface::release_stage;
pub(super) use self::veil::RIM;
use self::veil::Veil;
use super::light::{Light, PointerState};
use super::shading::{Lemon, Point};

const CELL: f32 = 6.;
const CELL_PX: usize = 6;
const STRIP_ROWS: usize = 12;
const ORBIT_SPEED: f32 = 0.9;

static EPOCH: LazyLock<Instant> = LazyLock::new(Instant::now);

#[derive(Clone)]
pub(super) enum Lamp {
    Pointer(Rc<RefCell<Light>>),
    Orbit,
    Front,
}

pub(super) fn stage(lamp: Lamp, cx: &App) -> impl IntoElement {
    cells(lamp, None, cx)
}

pub(super) fn veil(fallen: f32, cx: &App) -> impl IntoElement {
    cells(Lamp::Front, Some(fallen), cx)
}

fn cells(lamp: Lamp, fallen: Option<f32>, cx: &App) -> impl IntoElement {
    let palette = Palette::new(cx);
    canvas(
        |_, _, _| (),
        move |bounds, _, window, cx| {
            if let Some(grid) = Grid::over(bounds) {
                draw(&lamp, fallen, &palette, &grid, window, cx);
            }
        },
    )
    .absolute()
    .inset_0()
    .size_full()
}

struct Grid {
    origin: Point,
    extent: Point,
    columns: usize,
    rows: usize,
}

impl Grid {
    fn over(bounds: Bounds<Pixels>) -> Option<Self> {
        let extent = (f32::from(bounds.size.width), f32::from(bounds.size.height));
        (extent.0 > 0. && extent.1 > 0.).then(|| Self {
            origin: (f32::from(bounds.origin.x), f32::from(bounds.origin.y)),
            extent,
            columns: (extent.0 / CELL).ceil() as usize,
            rows: (extent.1 / CELL).ceil() as usize,
        })
    }

    fn middle(&self, column: usize) -> f32 {
        self.origin.0 + column as f32 * CELL + CELL / 2.
    }
}

impl Lamp {
    fn elapsed(&self, window: &Window, cx: &App) -> f32 {
        if matches!(self, Self::Front) || cx.reduce_motion() {
            return 0.;
        }
        window.request_animation_frame();
        EPOCH.elapsed().as_secs_f32()
    }

    fn pointer(&self, cx: &App) -> PointerState {
        let Self::Pointer(light) = self else {
            return PointerState::default();
        };
        let mut light = light.borrow_mut();
        if !cx.reduce_motion() {
            light.step(Instant::now());
        }
        light.snapshot()
    }

    fn position(&self, lemon: &Lemon, pointer: &PointerState, elapsed: f32) -> Point {
        match self {
            Self::Pointer(_) => pointer.at.unwrap_or_else(|| lemon.resting_light()),
            Self::Front => lemon.center(),
            Self::Orbit => lemon.orbit(elapsed * ORBIT_SPEED),
        }
    }
}

fn draw(
    lamp: &Lamp,
    fallen: Option<f32>,
    palette: &Palette,
    grid: &Grid,
    window: &mut Window,
    cx: &mut App,
) {
    let elapsed = lamp.elapsed(window, cx);
    let pointer = lamp.pointer(cx);
    let lemon = Lemon::framed_interactive(
        grid.origin,
        grid.extent,
        pointer.at,
        pointer.vel,
        pointer.wobble,
        elapsed,
    );
    let light = lamp.position(&lemon, &pointer, elapsed);
    let scene = Scene::new(lemon, light, &pointer);
    let veil = fallen.map(|fallen| Veil::new(scene.lemon.center(), grid, fallen));
    let region = if veil.is_some() {
        Region {
            rows: 0..grid.rows,
            columns: 0..grid.columns,
        }
    } else {
        scene.region(grid.origin, grid.columns, grid.rows)
    };

    let (width, height) = (grid.columns * CELL_PX, grid.rows * CELL_PX);
    let surface = cx.default_global::<Surface>();
    let Some(texture) = surface.texture((width, height), window) else {
        return;
    };
    let rows = surface.rows_to_redraw(region.rows.clone());
    surface.standing.clear();
    surface.standing.resize(grid.columns, true);
    surface.pixels.resize(width * STRIP_ROWS * CELL_PX * 4, 0);
    for first in rows.clone().step_by(STRIP_ROWS) {
        let last = (first + STRIP_ROWS).min(rows.end);
        let height = (last - first) * CELL_PX;
        let pixels = &mut surface.pixels[..width * height * 4];
        pixels.fill(0);
        let mut strip = Strip { pixels, width };
        for row in first.max(region.rows.start)..last.min(region.rows.end) {
            let top = (row - first) * CELL_PX;
            if let Some(veil) = &veil {
                veil.draw_row((row, top), grid, palette, &mut strip, &mut surface.standing);
            }
            let light = scene.row(grid.origin.1 + row as f32 * CELL + CELL / 2.);
            for column in region.columns.clone() {
                if !surface.standing[column] {
                    continue;
                }
                let x = grid.middle(column);
                let Some(cell) = scene.cell(palette, &light, x, (column, row)) else {
                    continue;
                };
                let at = (column * CELL_PX + cell.inset, top + cell.inset);
                let side = CELL_PX - 1 - cell.inset * 2;
                if veil.is_some() {
                    strip.blend(at, side, cell.color);
                } else {
                    strip.fill(at, side, cell.color);
                }
            }
        }
        let area = Bounds::new(
            point(DevicePixels(0), DevicePixels((first * CELL_PX) as i32)),
            size(DevicePixels(width as i32), DevicePixels(height as i32)),
        );
        let _ = window.update_dynamic_texture(texture, area, strip.pixels, (width * 4) as u32);
    }
    let origin = point(px(grid.origin.0), px(grid.origin.1));
    let area = Bounds::new(origin, size(px(width as f32), px(height as f32)));
    let _ = window.paint_dynamic_texture(area, texture);

    if veil.is_none() {
        motes::draw(&scene, grid, palette, elapsed, window);
    }
}
