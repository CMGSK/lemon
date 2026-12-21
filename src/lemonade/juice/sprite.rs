//! A lemon drawn as GPU sprites. Each layer of it (rind, peel, leaf, shine)
//! is an SVG rasterized once into the sprite atlas at a set size. Every
//! frame then only places, turns and stretches those tiles on the GPU, so a
//! moving pile costs no shape building on the CPU.

use std::f32::consts::TAU;
use std::sync::LazyLock;

use gpui_kit::*;

use super::pile::Pose;

const PEEL: u32 = 0xffe135;
const PULP: u32 = 0x3b2a00;
const LEAF: u32 = 0x4caf27;

/// The lemon every layer is drawn as: half its length and girth, about the
/// biggest that drops, so the GPU only ever shrinks the tiles.
const LONG: f32 = 20.;
const WIDE: f32 = 16.;
/// Half the square each layer is drawn in, roomy enough for the leaf.
const HALF_BOX: f32 = 30.;
/// Points around each outline.
const OUTLINE_POINTS: usize = 64;

struct Layer {
    key: &'static str,
    svg: String,
}

impl Layer {
    fn new(key: &'static str, shapes: &[Vec<(f32, f32)>]) -> Self {
        let paths: String = shapes
            .iter()
            .map(|points| {
                let d: Vec<String> = points
                    .iter()
                    .map(|(x, y)| format!("{:.2} {:.2}", x + HALF_BOX, y + HALF_BOX))
                    .collect();
                format!("<path d=\"M{}Z\"/>", d.join("L"))
            })
            .collect();
        let side = HALF_BOX * 2.;
        Self {
            key,
            svg: format!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{side}\" height=\"{side}\" viewBox=\"0 0 {side} {side}\">{paths}</svg>"
            ),
        }
    }
}

struct Layers {
    leaf_rind: Layer,
    leaf: Layer,
    rind: Layer,
    peel: Layer,
    shine: Layer,
}

static LAYERS: LazyLock<Layers> = LazyLock::new(|| {
    let leaf = |grow: f32| {
        oval(
            (LONG * 0.9, 0.),
            0.9,
            LONG * 0.42 + grow,
            WIDE * 0.22 + grow,
            0.,
        )
    };
    // The pointed ends of a lemon.
    let nub = WIDE * 0.3;
    Layers {
        leaf_rind: Layer::new("lemon_juice/leaf_rind", &[leaf(1.5)]),
        leaf: Layer::new("lemon_juice/leaf", &[leaf(0.)]),
        rind: Layer::new(
            "lemon_juice/rind",
            &[oval((0., 0.), 0., LONG + 2.5, WIDE + 2.5, nub)],
        ),
        peel: Layer::new("lemon_juice/peel", &[oval((0., 0.), 0., LONG, WIDE, nub)]),
        shine: Layer::new(
            "lemon_juice/shine",
            &[oval((0., 0.), 0., LONG * 0.3, WIDE * 0.18, 0.)],
        ),
    }
});

/// Paints one lemon, its pile's top left corner at `origin`.
pub(super) fn paint(pose: &Pose, origin: Point<Pixels>, window: &mut Window, cx: &App) {
    let layers = &*LAYERS;
    let stretch = size(pose.long / LONG, pose.wide / WIDE);
    let centre = (pose.x, pose.y);
    if pose.leaf {
        place(
            &layers.leaf_rind,
            centre,
            pose.angle,
            stretch,
            PULP,
            1.,
            origin,
            window,
            cx,
        );
        place(
            &layers.leaf,
            centre,
            pose.angle,
            stretch,
            LEAF,
            1.,
            origin,
            window,
            cx,
        );
    }
    place(
        &layers.rind,
        centre,
        pose.angle,
        stretch,
        PULP,
        1.,
        origin,
        window,
        cx,
    );
    place(
        &layers.peel,
        centre,
        pose.angle,
        stretch,
        PEEL,
        1.,
        origin,
        window,
        cx,
    );
    // A shine that stays on the upper left however the lemon turns.
    let shine = (pose.x - pose.long * 0.32, pose.y - pose.wide * 0.4);
    place(
        &layers.shine,
        shine,
        -0.5,
        stretch,
        0xffffff,
        0.6,
        origin,
        window,
        cx,
    );
}

/// Draws `layer` centred on `centre`, turned by `angle` and stretched by
/// `stretch` on the GPU.
#[allow(clippy::too_many_arguments)]
fn place(
    layer: &Layer,
    centre: (f32, f32),
    angle: f32,
    stretch: Size<f32>,
    color: u32,
    alpha: f32,
    origin: Point<Pixels>,
    window: &mut Window,
    cx: &App,
) {
    let centre = origin + point(px(centre.0), px(centre.1));
    let half = px(HALF_BOX);
    let bounds = Bounds::new(centre - point(half, half), size(half * 2., half * 2.));
    let scale = window.scale_factor();
    let pivot = point(
        ScaledPixels(f32::from(centre.x) * scale),
        ScaledPixels(f32::from(centre.y) * scale),
    );
    let turn = TransformationMatrix::unit()
        .translate(pivot)
        .rotate(radians(angle))
        .scale(stretch)
        .translate(point(-pivot.x, -pivot.y));
    let color = Hsla::from(rgb(color)).opacity(alpha);
    window
        .paint_svg(
            bounds,
            layer.key.into(),
            Some(layer.svg.as_bytes()),
            turn,
            color,
            cx,
        )
        .ok();
}

/// An ellipse turned by `angle`, its ends drawn out into points by `nub`.
fn oval(centre: (f32, f32), angle: f32, long: f32, wide: f32, nub: f32) -> Vec<(f32, f32)> {
    let (cos, sin) = (angle.cos(), angle.sin());
    (0..OUTLINE_POINTS)
        .map(|k| {
            let t = k as f32 / OUTLINE_POINTS as f32 * TAU;
            let (c, s) = (t.cos(), t.sin());
            let x = long * c + nub * c.signum() * c.abs().powi(12);
            let y = wide * s;
            (centre.0 + x * cos - y * sin, centre.1 + x * sin + y * cos)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use resvg::usvg;

    /// Every layer is an SVG the atlas can rasterize, and all of it, leaf
    /// included, fits inside the square it is drawn in.
    #[::core::prelude::v1::test]
    fn every_layer_fits_its_tile() {
        let layers = &*LAYERS;
        let all = [
            &layers.leaf_rind,
            &layers.leaf,
            &layers.rind,
            &layers.peel,
            &layers.shine,
        ];
        for layer in all {
            let tree = usvg::Tree::from_data(layer.svg.as_bytes(), &usvg::Options::default())
                .unwrap_or_else(|error| panic!("{}: {error}", layer.key));
            let drawn = tree.root().abs_bounding_box();
            let side = HALF_BOX * 2.;
            assert!(
                drawn.left() > 0.
                    && drawn.top() > 0.
                    && drawn.right() < side
                    && drawn.bottom() < side,
                "{} spills out: {drawn:?}",
                layer.key
            );
        }
    }
}
