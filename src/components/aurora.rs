//! Soft light drifting up from the bottom of a pane, in the theme's own link,
//! online and accent colours, so it belongs to whatever theme is on, custom
//! and downloaded ones included.
//!
//! GPUI has no blur filter, so each blob is an empty ellipse whose shadow,
//! blurred far past its edge, is the light.

use std::f32::consts::TAU;
use std::time::Instant;

use gpui_kit::*;

use crate::design::tokens::Tokens;

/// How far the blur spreads each blob past its ellipse.
const BLUR: f32 = 140.;

/// Where a blob rests and how it drifts, all as fractions of the pane.
struct Blob {
    left: f32,
    top: f32,
    width: f32,
    height: f32,
    /// The farthest it drifts from where it rests.
    reach: (f32, f32),
    /// Seconds for one drift out and back.
    period: f32,
}

/// Two broad blobs low at either side, a third rising between them.
const BLOBS: [Blob; 3] = [
    Blob {
        left: -0.10,
        top: 0.65,
        width: 0.62,
        height: 0.80,
        reach: (0.19, -0.10),
        period: 18.,
    },
    Blob {
        left: 0.50,
        top: 0.70,
        width: 0.62,
        height: 0.80,
        reach: (-0.17, -0.06),
        period: 22.,
    },
    Blob {
        left: 0.25,
        top: 0.82,
        width: 0.50,
        height: 0.80,
        reach: (0.06, -0.14),
        period: 26.,
    },
];

/// The blob's top-left corner `seconds` in, easing out to its reach and back.
fn drifted(blob: &Blob, seconds: f32) -> (f32, f32) {
    let out = 0.5 - 0.5 * (TAU * seconds / blob.period).cos();
    (
        blob.left + blob.reach.0 * out,
        blob.top + blob.reach.1 * out,
    )
}

/// Fills its parent, which must be `relative`, from behind its other
/// children: put it first.
#[derive(IntoElement)]
pub struct Aurora {
    id: ElementId,
}

impl Aurora {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self { id: id.into() }
    }
}

impl RenderOnce for Aurora {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let started = *window
            .use_keyed_state(self.id.clone(), cx, |_, _| Instant::now())
            .read(cx);
        let still = cx.reduce_motion();
        if !still {
            window.request_animation_frame();
        }
        let seconds = if still {
            0.
        } else {
            started.elapsed().as_secs_f32()
        };
        let t = Tokens::get(cx);
        let strength = if t.is_dark() { 0.30 } else { 0.24 };
        let colors = [
            t.link.opacity(strength),
            t.online.opacity(strength),
            t.accent.opacity(strength * 0.7),
        ];
        div()
            .absolute()
            .inset_0()
            .overflow_hidden()
            .children(BLOBS.iter().zip(colors).map(|(blob, color)| {
                let (left, top) = drifted(blob, seconds);
                div()
                    .absolute()
                    .left(relative(left))
                    .top(relative(top))
                    .w(relative(blob.width))
                    .h(relative(blob.height))
                    .rounded_full()
                    .shadow(vec![BoxShadow {
                        color,
                        offset: point(px(0.), px(0.)),
                        blur_radius: px(BLUR),
                        spread_radius: px(0.),
                        inset: false,
                    }])
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::{BLOBS, drifted};

    #[test]
    fn a_blob_rests_then_reaches_out_and_comes_back() {
        let blob = &BLOBS[0];
        assert_eq!(drifted(blob, 0.), (blob.left, blob.top));
        let (left, top) = drifted(blob, blob.period / 2.);
        assert!((left - (blob.left + blob.reach.0)).abs() < 1e-5);
        assert!((top - (blob.top + blob.reach.1)).abs() < 1e-5);
        let (left, top) = drifted(blob, blob.period);
        assert!((left - blob.left).abs() < 1e-5 && (top - blob.top).abs() < 1e-5);
    }

    #[test]
    fn every_blob_keeps_some_light_in_the_pane() {
        for blob in &BLOBS {
            for step in 0..=20 {
                let (left, top) = drifted(blob, blob.period * step as f32 / 20.);
                assert!(top < 1. && left < 1. && left + blob.width > 0.);
            }
        }
    }
}
