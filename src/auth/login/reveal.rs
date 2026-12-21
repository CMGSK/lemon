//! The burst that opens the app after signing in: the lemon, lit head-on,
//! breaks into cells from its middle outward and the app shows through
//! where they fall.

use std::time::{Duration, Instant};

use gpui_kit::*;

use super::stage::{RIM, veil};

/// How long the burst runs, in time actually drawn.
const LENGTH: Duration = Duration::from_millis(950);
/// A beat with the whole lemon lit before it starts to break.
const HOLD: Duration = Duration::from_millis(120);
/// The most one frame moves the burst along. The main view's first frames
/// can be slow, and a burst that jumps past them looks like it stuttered;
/// held to this, it slows down for them instead.
const LONGEST_FRAME: Duration = Duration::from_millis(1000 / 50);

/// A view of its own, so asking for its frames redraws only the burst and
/// not the app beneath it.
pub struct Reveal {
    shown: Duration,
    last_frame: Option<Instant>,
}

/// The burst has finished and can be dropped.
pub struct Revealed;

impl EventEmitter<Revealed> for Reveal {}

impl Reveal {
    pub fn new() -> Self {
        Self {
            shown: Duration::ZERO,
            last_frame: None,
        }
    }

    fn advance(&mut self, now: Instant) {
        if let Some(last) = self.last_frame {
            self.shown += now.saturating_duration_since(last).min(LONGEST_FRAME);
        }
        self.last_frame = Some(now);
    }
}

impl Render for Reveal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.advance(Instant::now());
        if self.shown >= LENGTH {
            cx.emit(Revealed);
        } else {
            window.request_animation_frame();
        }
        div()
            .absolute()
            .inset_0()
            .child(veil(fallen(self.shown), cx))
    }
}

/// How far down the fall order cells have gone after `shown`: slow while
/// the lemon itself breaks, faster as the edge races to the corners, and
/// past the last cell and its rim by the end.
fn fallen(shown: Duration) -> f32 {
    let run = (LENGTH - HOLD).as_secs_f32();
    let progress = (shown.saturating_sub(HOLD).as_secs_f32() / run).clamp(0., 1.);
    progress.powf(1.5) * (1. + RIM)
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::{HOLD, LENGTH, LONGEST_FRAME, RIM, Reveal, fallen};

    #[test]
    fn nothing_falls_during_the_hold_and_everything_has_by_the_end() {
        assert_eq!(fallen(Duration::ZERO), 0.);
        assert_eq!(fallen(HOLD), 0.);
        assert!(fallen(LENGTH) >= 1. + RIM - f32::EPSILON);
    }

    #[test]
    fn the_fall_only_moves_forward() {
        let steps: Vec<f32> = (0..=20).map(|step| fallen(LENGTH * step / 20)).collect();
        assert!(steps.windows(2).all(|pair| pair[0] <= pair[1]));
    }

    #[test]
    fn a_slow_frame_moves_the_burst_one_frame_at_most() {
        let start = Instant::now();
        let mut reveal = Reveal::new();
        reveal.advance(start);
        assert_eq!(reveal.shown, Duration::ZERO);
        reveal.advance(start + Duration::from_millis(400));
        assert_eq!(reveal.shown, LONGEST_FRAME);
        reveal.advance(start + Duration::from_millis(410));
        assert_eq!(reveal.shown, LONGEST_FRAME + Duration::from_millis(10));
    }
}
