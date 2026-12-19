//! The flood that pours Lemon mode in or out. Juice rises over the window,
//! the theme changes while it covers everything, and it drains away to show
//! the new look. Pouring out uses paler, fizzier lemonade.

mod tide;

use std::time::Instant;

use gpui_kit::*;

use crate::settings::AppSettings;

/// The flood has drained away and can go.
pub(crate) struct Drained;

pub(crate) struct LemonFlood {
    started: Instant,
    pour: Pour,
    _run: Task<()>,
}

impl EventEmitter<Drained> for LemonFlood {}

/// What is poured: juice going in, lemonade coming out.
#[derive(Clone, Copy)]
struct Pour {
    /// The juice in front and the darker layer showing behind it.
    front: u32,
    back: u32,
    foam: u32,
    bubbles: usize,
}

const JUICE: Pour = Pour {
    front: 0xffd60a,
    back: 0xf0a000,
    foam: 0xfff3a6,
    bubbles: 28,
};

const LEMONADE: Pour = Pour {
    front: 0xfff4b0,
    back: 0xffe066,
    foam: 0xffffff,
    bubbles: 90,
};

/// Points along the surface, this many pixels apart.
const SURFACE_STEP: f32 = 12.;
/// How thick the foam on the surface is.
const FOAM: f32 = 6.;
/// How far the layer behind stands above the front one.
const BEHIND: f32 = 18.;

impl LemonFlood {
    /// Starts pouring: juice into Lemon mode when `lemon`, lemonade out of it
    /// otherwise.
    pub(crate) fn new(lemon: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let run = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(tide::FLIP).await;
            if this
                .update(cx, |_, cx| AppSettings::update(cx, |s| s.lemon = lemon))
                .is_err()
            {
                return;
            }
            cx.background_executor()
                .timer(tide::DONE - tide::FLIP)
                .await;
            this.update(cx, |_, cx| cx.emit(Drained)).ok();
        });
        Self {
            started: Instant::now(),
            pour: if lemon { JUICE } else { LEMONADE },
            _run: run,
        }
    }
}

impl Render for LemonFlood {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        window.request_animation_frame();
        let t = self.started.elapsed().as_secs_f32();
        let pour = self.pour;
        div()
            .id("lemon-flood")
            .absolute()
            .inset_0()
            .occlude()
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, _| paint_flood(pour, t, bounds, window),
                )
                .size_full(),
            )
    }
}

fn paint_flood(pour: Pour, t: f32, bounds: Bounds<Pixels>, window: &mut Window) {
    let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
    let at = |x: f32, y: f32| bounds.origin + point(px(x), px(y));
    let wave = |phase: f32, lift: f32| -> Vec<(f32, f32)> {
        let steps = (width / SURFACE_STEP).ceil() as usize;
        (0..=steps)
            .map(|k| {
                let x = (k as f32 * SURFACE_STEP).min(width);
                (x, tide::surface(t, x, height, phase) - lift)
            })
            .collect()
    };
    // Each layer is everything under its surface.
    let fill_under = |surface: &[(f32, f32)], color: u32, window: &mut Window| {
        let mut points: Vec<Point<Pixels>> = surface.iter().map(|&(x, y)| at(x, y)).collect();
        points.push(at(width, height));
        points.push(at(0., height));
        paint_polygon(&points, rgb(color).into(), window);
    };
    fill_under(&wave(1.7, BEHIND), pour.back, window);
    let front = wave(0., 0.);
    fill_under(&front, pour.front, window);
    // A band of foam riding the surface.
    let mut foam: Vec<Point<Pixels>> = front.iter().map(|&(x, y)| at(x, y)).collect();
    foam.extend(front.iter().rev().map(|&(x, y)| at(x, y + FOAM)));
    paint_polygon(&foam, Hsla::from(rgb(pour.foam)).opacity(0.85), window);
    for bubble in tide::bubbles(t, width, height, pour.bubbles) {
        let r = px(bubble.r);
        window.paint_quad(quad(
            Bounds::new(at(bubble.x, bubble.y) - point(r, r), size(r * 2., r * 2.)),
            r,
            Hsla::white().opacity(0.18),
            px(1.5),
            Hsla::white().opacity(0.6),
            BorderStyle::default(),
        ));
    }
}

fn paint_polygon(points: &[Point<Pixels>], color: Hsla, window: &mut Window) {
    let mut path = PathBuilder::fill();
    path.add_polygon(points, true);
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}
