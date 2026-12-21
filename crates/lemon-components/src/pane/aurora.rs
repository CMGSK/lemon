use std::f32::consts::TAU;
use std::time::Duration;

use gpui_kit::*;

use lemon_theme::tokens::Tokens;

const BLUR: f32 = 140.;

struct Blob {
    left: f32,
    top: f32,
    width: f32,
    height: f32,
    reach: (f32, f32),
    period: f32,
}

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

fn drifted(blob: &Blob, seconds: f32) -> (f32, f32) {
    let out = 0.5 - 0.5 * (TAU * seconds / blob.period).cos();
    (
        blob.left + blob.reach.0 * out,
        blob.top + blob.reach.1 * out,
    )
}

const STEP: Duration = Duration::from_millis(50);

#[derive(Default)]
struct Clock {
    seconds: f32,
    step: Option<Task<()>>,
}

impl Clock {
    fn run(&mut self, cx: &mut Context<Self>) {
        if self.step.is_some() {
            return;
        }
        let from = cx.background_executor().now();
        self.step = Some(cx.spawn(async move |clock, cx| {
            cx.background_executor().timer(STEP).await;
            clock
                .update(cx, |clock, cx| {
                    clock.seconds += (cx.background_executor().now() - from).as_secs_f32();
                    clock.step = None;
                    cx.notify();
                })
                .ok();
        }));
    }
}

// The parent must be `relative`.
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
        let clock = window.use_keyed_state(self.id.clone(), cx, |_, _| Clock::default());
        if !cx.reduce_motion() && window.is_window_active() {
            clock.update(cx, Clock::run);
        }
        let seconds = clock.read(cx).seconds;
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
    use gpui_kit::{AppContext as _, TestAppContext};

    use super::{BLOBS, Clock, STEP, drifted};

    #[gpui_kit::test]
    fn the_light_moves_a_step_at_a_time_and_waits_to_be_asked_again(cx: &mut TestAppContext) {
        let clock = cx.new(|_| Clock::default());
        let seconds = |cx: &mut TestAppContext| clock.read_with(cx, |clock, _| clock.seconds);

        clock.update(cx, |clock, cx| {
            clock.run(cx);
            clock.run(cx);
        });
        cx.executor().advance_clock(STEP);
        cx.run_until_parked();
        assert_eq!(seconds(cx), STEP.as_secs_f32());

        cx.executor().advance_clock(STEP * 10);
        cx.run_until_parked();
        assert_eq!(seconds(cx), STEP.as_secs_f32());
    }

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
